//! Binding records and the cells they name (#834, 4b.6; `PRD/GC_PRD.md`
//! §11.6, home (a′)).
//!
//! A **cell** is a binding's location: its value, and its owner. A
//! **record** is a namespace's hold on a location: its cell, and its flags,
//! the word in one of the namespace's slots or scoped
//! entries. A namespace's own binding is a record over a cell of its own; an
//! import is a record over the exporter's cell, so the two share one
//! location and what either assigns the other sees (R7RS §5.2, #406). A
//! definition over an import, or an import over a definition, re-points the
//! record and never moves it, so a slot names one record for the
//! namespace's life.
//!
//! Each is a 32 B object of the non-moving space (5c.8, #1055; pairs until
//! then), which the collector marks by its layout, record → cell → value,
//! with no trace code here, and which nothing moves, so code may name one by
//! its address. `heap/block_records.rs` lays them out and is the one place
//! that reads or writes their words, each access guarded in a check build by
//! the stale-reference check (#621): a freed record or cell panics. Only
//! this crate makes or reads one; a program never
//! sees either as a value, since every read path of `Environment`
//! dereferences it.
//!
//! A host namespace's **read-through record** (#835) also has a parent: its
//! parent namespace's record for the name. Its cell names no binding, and
//! holds `TaggedValue::UNBOUND`. It is never in a slot. A define or an import
//! in the host namespace adopts it: the record becomes one of its own, in a
//! slot, keeping its word.
//!
//! A **placeholder** (#836) is a record with [`PLACEHOLDER`] set in its
//! flags, over a cell of its namespace's own holding
//! `TaggedValue::UNBOUND`: what code compiled in a parentless namespace links
//! for a name the namespace does not bind yet. It is never in a slot either:
//! the namespace's `PlaceholderStore` holds it, weakly. A define or an import
//! of the name adopts it as a read-through record is adopted, into a slot,
//! keeping its word, flags 0.
//!
//! The heap's **by-name record** (#836) is one more, flagged [`BY_NAME`],
//! over a free cell holding `TaggedValue::UNBOUND`, one per heap
//! (`Heap::by_name_record`): what a link table links for a name its
//! namespace reaches by a visible scoped definition, which is read by name.
//! It is in no slot and no store, and nothing adopts it or stores into its
//! cell, so every read through it finds `UNBOUND` and goes by name
//! (`LinkTable::read_cold`). It served a macro-expansion alias's name too,
//! until #837's second PR deleted the alias; it outlives that stack for
//! the shape that remains, which on a VM heap only a raw call makes (#837's
//! D5, #892).

use crate::Trace;
use crate::census::Site;
use crate::heap::Heap;
use crate::literal_pool::LinkKind;
use crate::scope::ScopeId;
use crate::tagged_value::TaggedValue;
use std::rc::Rc;

/// What a cell of the namespace numbered `env_id` holds as its owner:
/// the fixnum `env_id << 4`, the low bits left free: 4b.9's flags are a
/// record's ([`PLACEHOLDER`]), not a cell's. A free cell holds the fixnum 0,
/// which no namespace's tag is, since ids start at 1.
#[inline(always)]
fn owner_tag(env_id: u64) -> TaggedValue {
    debug_assert!(
        env_id != 0 && env_id < 1 << 56,
        "an environment id fits a cell's owner tag"
    );
    TaggedValue::fixnum((env_id << 4) as i64)
}

/// The identity of the object `word` names, less a check build's generation
/// stamp (#621): one made where a swept one was has the swept one's key
/// in every build.
#[inline(always)]
fn stamp_free(word: TaggedValue) -> u64 {
    word.stamp_free_bits()
}

/// A namespace's binding record (#834): its cell, the parent it reads
/// through if it does, and its flags, a fixnum: 0 or [`RELIED_ON`] for every
/// record in a slot or a scoped entry, and [`PLACEHOLDER`] for a placeholder,
/// which is in neither (#836). A namespace slot's word, and a namespace scoped entry's
/// word, is one of these. Never leaves this crate, and a program never sees
/// one as a value: every read path of `Environment` dereferences it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Trace)]
pub(crate) struct Record(TaggedValue);

/// A record's flag (#836): set on a placeholder, a record over a cell of its
/// namespace's own that holds `TaggedValue::UNBOUND`, made for code that
/// links a name the namespace does not bind (`Environment::link_record`),
/// and kept in the namespace's `PlaceholderStore`, never in a slot. Cleared
/// when a define or an import adopts it into a slot ([`Record::adopt`]).
pub(crate) const PLACEHOLDER: i64 = 1;

/// A record's flag (#836): set on the heap's by-name record alone
/// ([`Record::by_name`]), a record over a free cell that holds
/// `TaggedValue::UNBOUND` for good, which a link table links for a name its
/// namespace reaches by a visible scoped definition. Every read through it
/// goes by name; never in a slot or a store, never adopted.
pub(crate) const BY_NAME: i64 = 2;

/// A record's flag (#1482): set, for good, on a namespace's own record once
/// code is compiled that takes it to hold a primitive and does not read it
/// ([`Record::rely`]). A definition over an import, or an import, points the
/// record at another cell, and has only such code to tell.
pub(crate) const RELIED_ON: i64 = 4;

/// A location: its value and its owner, the fixnum
/// `env_id << 4` for the namespace whose cell it is, or 0 for a free cell
/// (an export with no binding behind it, a declaration's location).
///
/// Opaque outside this crate: no public constructor and no public reader. A
/// crate gets one from this crate and can only hand it back. Not branded: a
/// holder outside the heap's roots keeps it only while the registry entry, a
/// record or the context that made it does. A program never sees one as a
/// value; every read path of `Environment` dereferences it.
///
/// **Why an import is the exporter's cell.** R7RS §5.2 has an import name a
/// *binding*, so an importer and the library share one location: what the
/// library assigns later, the importer sees. Installing the value the
/// variable held at import time instead was #406 — every importer read a
/// stale copy, silently, and no suite caught it because none assigns a
/// variable another library imported.
///
/// **Every import shares, a primitive registered from Rust included.** A
/// first version copied those, reasoning that nothing can assign them and
/// that one program's `(set! car …)` should stay out of every other library.
/// Both halves were wrong. A Scheme library can re-export a primitive and
/// assign it later, and its importers then held exactly the stale copy this
/// sharing exists to remove — before or after the import deciding which. And
/// for a procedure they do not inline, chibi 0.12 and Gauche 0.9.15 agree
/// that the location is one: a program's `(set! list-copy …)` is seen by a
/// library that imported `list-copy`, and a library's by the program
/// (measured 2026-09-19; both rows are in `stdlib/library-bindings.scm`).
/// They differ from each other only where each inlines at compile time —
/// `car` is an opcode in chibi, `length` is inlined by Gauche — and Patina's
/// VM deoptimizes a `CallPrimitive` site when its primitive is rebound
/// precisely so that inlining is never observable. R7RS calls assigning an
/// imported binding "an error", so all of this is latitude; one location is
/// the answer that does not depend on what happened first. It was free when
/// measured the same day, interleaved with `main`: copying primitives
/// against sharing them made no difference on either backend.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Trace)]
pub struct BindingCell(TaggedValue);

impl BindingCell {
    /// A cell of the namespace numbered `env_id`, holding `value`.
    pub(crate) fn new_own(heap: &Heap, value: TaggedValue, env_id: u64) -> Self {
        BindingCell(heap.alloc_global_cell(value, owner_tag(env_id)))
    }

    /// A free cell, which no namespace owns, holding `value`.
    pub(crate) fn free(heap: &Heap, value: TaggedValue) -> Self {
        BindingCell(heap.alloc_global_cell(value, TaggedValue::fixnum(0)))
    }

    /// The cell's identity ([`Record::key`]), which every record over it has.
    pub(crate) fn key(self) -> u64 {
        stamp_free(self.0)
    }

    /// What the cell is bound to now: a variable's value, or a macro or the
    /// marker of a form where the name is a keyword.
    #[inline(always)]
    pub(crate) fn value(self, heap: &Heap) -> TaggedValue {
        match heap.cell_value(self.0) {
            TaggedValue::UNBOUND => heap.cell_keyword(self.0),
            value => value,
        }
    }

    /// The value of the variable whose location this is, in two loads, or
    /// `TaggedValue::UNBOUND` where it has none: also where the name is a
    /// keyword (#1624), which [`BindingCell::value`] answers. What code that
    /// runs reads, and the test for `UNBOUND` is the only one it makes.
    #[inline(always)]
    pub(crate) fn variable(self, heap: &Heap) -> TaggedValue {
        heap.cell_value(self.0)
    }

    /// Bind the cell to `value`, a keyword or not, logged at `site` with the
    /// cell as holder ([`Heap::bind_cell`]): a definition's store.
    #[inline]
    pub(crate) fn bind(self, heap: &Heap, value: TaggedValue, site: Site) {
        heap.bind_cell(self.0, value, site);
    }

    /// Store `value` into the cell of a variable, which [`BindingCell::variable`]
    /// has just shown to have a value ([`Heap::store_cell`]).
    #[inline(always)]
    pub(crate) fn store(self, heap: &Heap, value: TaggedValue, site: Site) {
        debug_assert!(self.variable(heap) != TaggedValue::UNBOUND);
        heap.store_cell(self.0, value, site);
    }

    /// Assign `value` to the variable whose location this is. Answers
    /// `false`, and stores nothing, where it has no value: an assignment binds
    /// no name, and makes no variable of a keyword (#1624).
    #[inline]
    #[must_use = "`false` is an error, which the caller reports"]
    pub(crate) fn assign(self, heap: &Heap, value: TaggedValue, site: Site) -> bool {
        if self.variable(heap) == TaggedValue::UNBOUND {
            return false;
        }
        self.store(heap, value, site);
        true
    }

    /// Whether this is a cell of the namespace numbered `env_id`'s own.
    #[inline]
    pub(crate) fn owned_by(self, heap: &Heap, env_id: u64) -> bool {
        heap.cell_owner(self.0) == owner_tag(env_id)
    }

    /// The location this cell is, as `Environment::binding_location`
    /// answers it: its word, stamp and all, as an integer identity.
    #[inline]
    pub(crate) fn location(self) -> crate::environment::BindingLocation {
        crate::environment::BindingLocation::Cell(self.0.raw())
    }

    /// The cell's word, stamp and all: for a check build's test that it is
    /// live, and the tests that watch its granule.
    pub(crate) fn word(self) -> TaggedValue {
        self.0
    }
}

impl Record {
    /// Whether `word` is a binding record's word rather than an immediate
    /// in its place (`UNBOUND` in a link table's entry): the one test of a
    /// record's representation (5c.2, #1055), an object of the collector's
    /// blocks.
    #[inline(always)]
    pub(crate) fn is_record(word: TaggedValue) -> bool {
        word.is_headered()
    }

    /// A record over `cell`, with no flags set.
    pub(crate) fn new(heap: &Heap, cell: BindingCell) -> Self {
        Record(heap.alloc_binding_record(cell.0, None, TaggedValue::fixnum(0)))
    }

    /// A placeholder over `cell` (#836): the record with [`PLACEHOLDER`]
    /// set. `cell` is a cell of the namespace's own holding
    /// `TaggedValue::UNBOUND`.
    pub(crate) fn placeholder(heap: &Heap, cell: BindingCell) -> Self {
        debug_assert_eq!(cell.value(heap), TaggedValue::UNBOUND);
        Record(heap.alloc_binding_record(cell.0, None, TaggedValue::fixnum(PLACEHOLDER)))
    }

    /// The heap's by-name record (#836): the record with [`BY_NAME`] set,
    /// over a free cell holding `TaggedValue::UNBOUND`, which nothing stores
    /// into. Made once a heap, by `Heap::by_name_record`, which roots it.
    pub(crate) fn by_name(heap: &Heap) -> Self {
        let cell = BindingCell::free(heap, TaggedValue::UNBOUND);
        Record(heap.alloc_binding_record(cell.0, None, TaggedValue::fixnum(BY_NAME)))
    }

    /// Whether this record is the heap's by-name record ([`BY_NAME`]).
    #[inline]
    pub(crate) fn is_by_name(self, heap: &Heap) -> bool {
        heap.record_flags(self.0) == TaggedValue::fixnum(BY_NAME)
    }

    /// Whether this record is a placeholder ([`PLACEHOLDER`]), not yet
    /// adopted (#836).
    #[inline]
    pub(crate) fn is_placeholder(self, heap: &Heap) -> bool {
        heap.record_flags(self.0) == TaggedValue::fixnum(PLACEHOLDER)
    }

    /// Whether this record is one a namespace's slot may hold (Rule 1,
    /// #836): no flag but [`RELIED_ON`], and no parent it reads through.
    #[inline]
    pub(crate) fn is_own(self, heap: &Heap) -> bool {
        let flags = heap.record_flags(self.0);
        [0, RELIED_ON].map(TaggedValue::fixnum).contains(&flags)
            && self.parent_record(heap).is_none()
    }

    /// Note that code is compiled which takes this record's binding to hold
    /// the primitive it holds now, and does not read it ([`RELIED_ON`]). The
    /// compiler judges a callee by a record that a link may name, so by one
    /// of a namespace's own ([`refused_as_a_link`](Self::refused_as_a_link)).
    pub(crate) fn rely(self, heap: &Heap) {
        debug_assert!(self.is_own(heap), "compiled code relies on an own record");
        heap.set_record_flags(self.0, TaggedValue::fixnum(RELIED_ON));
    }

    /// What this record of the namespace `env_id` is bound to, if a definition
    /// or an import that binds it to something else may take that from code
    /// compiled before: where code relies on the record, or where the record
    /// is over a cell of the namespace's own, which a definition stores into
    /// and an importer's record may name too.
    pub(crate) fn relied_on_value(self, heap: &Heap, env_id: u64) -> Option<TaggedValue> {
        let relied_on = heap.record_flags(self.0) == TaggedValue::fixnum(RELIED_ON)
            || self.cell(heap).owned_by(heap, env_id);
        relied_on.then(|| self.value(heap))
    }

    /// Before this record of the namespace `env_id` is bound to `value`, by a
    /// definition, an import or a macro's: where compiled code may take the
    /// name to hold the primitive that it holds now, the machine has to tell
    /// that code ([`Heap::take_hidden_primitives`]). Noted here, since the
    /// expander makes such a binding too, and not the machine alone (#1624,
    /// #1642). One to what the name holds already takes nothing.
    pub(crate) fn tell_of_rebinding(self, heap: &Heap, env_id: u64, value: TaggedValue) {
        if let Some(old) = self.relied_on_value(heap, env_id)
            && old != value
            && heap.is_primitive(old)
        {
            heap.note_hidden_primitive(old);
        }
    }

    /// The record a namespace's slot or scoped entry holds as `word`.
    #[inline(always)]
    pub(crate) fn from_word(word: TaggedValue) -> Self {
        debug_assert!(Record::is_record(word), "a namespace's word is its record");
        Record(word)
    }

    /// The word a namespace's slot or scoped entry holds for this record.
    #[inline(always)]
    pub(crate) fn word(self) -> TaggedValue {
        self.0
    }

    /// A host namespace's read-through record over `parent`, its parent
    /// namespace's record for the same name (#835), its cell `unbound` and
    /// its parent `parent`. `unbound` is the host namespace's cell holding
    /// `TaggedValue::UNBOUND`, so a read that does not ask whether it reads
    /// through answers that marker rather than a stale value.
    pub(crate) fn read_through(heap: &Heap, unbound: BindingCell, parent: Record) -> Self {
        debug_assert_eq!(unbound.value(heap), TaggedValue::UNBOUND);
        debug_assert!(
            parent.parent_record(heap).is_none(),
            "a record reads through an own record"
        );
        Record(heap.alloc_binding_record(unbound.0, Some(parent.0), TaggedValue::fixnum(0)))
    }

    /// The record this one reads through, or `None` for a record of its own.
    #[inline]
    pub(crate) fn parent_record(self, heap: &Heap) -> Option<Record> {
        heap.record_parent(self.0).map(Record)
    }

    /// The cell this record's binding is now: its own, or for a read-through
    /// record the cell its parent's record names now. A `set!` through it
    /// stores here, into the parent's cell (#835): a linked `StoreGlobal`'s
    /// through a host namespace's read-through record
    /// (`LinkTable::assignee`, #836).
    pub(crate) fn resolved_cell(self, heap: &Heap) -> BindingCell {
        match self.parent_record(heap) {
            Some(parent) => parent.cell(heap),
            None => self.cell(heap),
        }
    }

    /// The cell this record names now. A read-through record's is the cell
    /// that names no binding, so a check build refuses to read one here: its
    /// binding is its parent's ([`Record::resolved_cell`], #835).
    #[inline(always)]
    pub(crate) fn cell(self, heap: &Heap) -> BindingCell {
        if crate::heap::GC_CHECK && self.parent_record(heap).is_some() {
            read_through_as_own();
        }
        BindingCell(heap.record_cell(self.0))
    }

    /// The cell this record holds, unchecked: for a record of its own its
    /// cell, and for a read-through record, the by-name record or a
    /// placeholder a cell holding `TaggedValue::UNBOUND`. For the linked
    /// reads and stores (`LinkTable::get`, `LinkTable::assignee`, #836),
    /// which test the value for `UNBOUND` and take the cold path on it, so
    /// they skip [`Record::cell`]'s check-build refusal of a read-through
    /// record, which is for a read that would take that marker as a value.
    #[inline(always)]
    pub(crate) fn held_cell(self, heap: &Heap) -> BindingCell {
        BindingCell(heap.record_cell(self.0))
    }

    /// What the cell this record names holds now.
    #[inline(always)]
    pub(crate) fn value(self, heap: &Heap) -> TaggedValue {
        self.cell(heap).value(heap)
    }

    /// Point this record at `cell` instead ([`Heap::set_record_cell`]): a
    /// definition over an import, or an import over a binding.
    #[inline]
    pub(crate) fn repoint(self, heap: &Heap, cell: BindingCell) {
        heap.set_record_cell(self.0, cell.0);
    }

    /// A define or an import of the name in its namespace: this read-through
    /// record of a host namespace's (#835), or this placeholder (#836),
    /// becomes a record of its own over `cell`, flags 0
    /// ([`Heap::adopt_record`]). Its word does not change, so code that
    /// linked it reads `cell` from now on.
    pub(crate) fn adopt(self, heap: &Heap, cell: BindingCell) {
        debug_assert!(
            self.parent_record(heap).is_some() || self.is_placeholder(heap),
            "only a read-through record or a placeholder is adopted"
        );
        heap.adopt_record(self.0, cell.0);
        if crate::code_log::enabled() {
            crate::code_log::write(&format!("BINDS {:x} {:x}\n", self.key(), cell.key()));
        }
    }

    /// Why this record is none a link may name, or `None` for one it may
    /// (#837): a placeholder, a read-through record and the heap's by-name
    /// record each hold `UNBOUND` where the linked read looks, so a pinned
    /// operand over one, or a macro's carried relink, would answer unbound
    /// for good instead of following an adoption. Every record a namespace's
    /// slot or scoped entry holds, and every fresh record over a cell
    /// (`Environment::early_link`, `Environment::relink_record`), may be
    /// linked, `Cx::unbound_link`'s among them, whose cell holds `UNBOUND`
    /// and which is to answer unbound for good (#1598). What a check build's `LinkTable::link_in` and
    /// `Heap::alloc_macro_with_relinks` refuse by.
    pub(crate) fn refused_as_a_link(self, heap: &Heap) -> Option<&'static str> {
        if self.is_placeholder(heap) {
            Some("a placeholder")
        } else if self.parent_record(heap).is_some() {
            Some("a read-through record")
        } else if self.is_by_name(heap) {
            Some("the by-name record")
        } else {
            None
        }
    }

    /// The record's identity: its word less a check build's generation
    /// stamp. Compared, never dereferenced: a record made in a swept
    /// record's slot has the swept record's key in every build, so a holder
    /// of keys must keep each record live while it holds its key (the
    /// rulings of 2026-11-03).
    #[inline]
    pub(crate) fn key(self) -> u64 {
        stamp_free(self.0)
    }
}

/// A reference to a binding record (#837): what an early-bound reference
/// links, the record the macro environment's own walk finds for the name
/// (`Environment::binding_hit`; the owner's ruling E1 of 2026-11-12), and
/// what a relinked reference links, the record of the binding its macro's
/// environment has for the mention (`Environment::relink_record`).
///
/// Opaque outside this crate, as [`BindingCell`] is: no public constructor,
/// and its reads take a borrow of the heap a trusted crate holds. Not
/// branded: a backend holds one only while something the collector traces
/// does — the literal pool of the compilation that found it
/// ([`LiteralPool::link`](crate::LiteralPool::link) is the only way to get
/// one), and from there a VM unit's link table or a tree-walker's
/// `CpsExprKind::LinkedVar` and `LinkedSet`. A safe crate holds one only
/// in passing: the desugarer holds a [`Linkable`], which a context brands,
/// and pools it as a [`Link`](crate::Link), and the CPS transform
/// (`patina-ir`) copies the link out of the live pool straight into the
/// node it builds, which the backend then traces.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Trace)]
pub struct BindingLink(Record);

impl BindingLink {
    /// The link to `record`.
    #[inline]
    pub(crate) fn new(record: Record) -> Self {
        BindingLink(record)
    }

    /// The record linked.
    #[inline(always)]
    pub(crate) fn record(self) -> Record {
        self.0
    }

    /// Note that code is compiled which takes the binding to hold the
    /// primitive it holds now, and does not read it (#1482).
    pub fn rely(self, heap: &Heap) {
        self.0.rely(heap);
    }

    /// The record's identity, less a check build's stamp
    /// ([`Record::key`]): a key for one compilation's maps, sound while
    /// the compilation's pool roots the record, which it does for the
    /// maps' whole life.
    #[inline]
    pub fn key(self) -> u64 {
        self.0.key()
    }

    /// What the binding holds now: record → cell → value, two loads, as
    /// `LinkTable::get` reads it; `None` where the cell holds `UNBOUND`,
    /// which only these do: a keyword's ([`bound`](Self::bound)),
    /// `Cx::unbound_link`'s record (#1598), and those of the kinds no link
    /// names (a placeholder, a read-through record, the by-name record).
    #[inline(always)]
    pub fn value(self, heap: &Heap) -> Option<TaggedValue> {
        let value = self.0.held_cell(heap).variable(heap);
        (value != TaggedValue::UNBOUND).then_some(value)
    }

    /// What the name is bound to, a variable's value or the macro or form of a
    /// keyword: what the expander reads, and where there is no
    /// [`value`](Self::value), why (#1624).
    pub fn bound(self, heap: &Heap) -> Option<TaggedValue> {
        let bound = self.0.held_cell(heap).value(heap);
        (bound != TaggedValue::UNBOUND).then_some(bound)
    }

    /// Store `value` into the binding: into the record's cell, through the
    /// funnel, logged as a store through a namespace's slot
    /// (`Site::EnvSetSlot`), as `LinkTable::assign` logs the VM's. The
    /// tree-walker's write of a linked `set!` (#837). Answers `false`, and
    /// stores nothing, where the cell holds `UNBOUND`, which no assignment
    /// binds: [`value`](Self::value)'s `None`.
    #[inline]
    #[must_use = "`false` is an unbound variable, which the caller reports"]
    pub fn assign(self, heap: &Heap, value: TaggedValue) -> bool {
        self.0.held_cell(heap).assign(heap, value, Site::EnvSetSlot)
    }
}

/// A binding record a context found (#837), branded by that context as a
/// [`Value`](crate::Value) is: what `Cx::early_link` answers and
/// [`LiteralPool::add_link`](crate::LiteralPool::add_link) takes. A safe
/// crate can hold one only while its context lives, beneath which nothing
/// collects (#702), so it cannot pool a record a collection has freed:
/// a handle kept from one form and pooled in another after a collection
/// does not compile.
///
/// ```compile_fail
/// use patina_core::{GcDriver, Instance, NamespaceView, environment::Environment, new_shared_heap};
/// use std::rc::Rc;
///
/// let heap = new_shared_heap();
/// let instance = Instance::default();
/// let mut driver = GcDriver::acquire(&heap).unwrap();
/// let ns = Rc::new(Environment::with_heap(&heap));
/// let found = driver.mutate(&instance, |cx| {
///     cx.early_link(NamespaceView::of(&ns), "count").map(|(_, linkable)| linkable)
/// });
/// ```
///
/// Its twin, which pools the handle in the context that found it:
///
/// ```
/// use patina_core::{GcDriver, Instance, LiteralPool, NamespaceView, environment::Environment, new_shared_heap};
/// use std::rc::Rc;
///
/// let heap = new_shared_heap();
/// let instance = Instance::default();
/// let mut driver = GcDriver::acquire(&heap).unwrap();
/// let pool = LiteralPool::new(&heap.borrow());
/// let ns = Rc::new(Environment::with_heap(&heap));
/// let linked = driver.mutate(&instance, |cx| {
///     cx.early_link(NamespaceView::of(&ns), "count").map(|(_, linkable)| pool.add_link(linkable))
/// });
/// assert_eq!(linked, None, "nothing binds `count`");
/// ```
#[derive(Clone, Copy)]
pub struct Linkable<'gc> {
    link: BindingLink,
    /// What found the record: early binding or relinking, which the pool
    /// copies into the [`Link`](crate::Link) it answers.
    kind: LinkKind,
    _brand: crate::value::Brand<'gc>,
}

impl<'gc> Linkable<'gc> {
    /// `link`, found by `kind`, branded `'gc`. The caller holds a context
    /// of that brand, and the record is live in it.
    #[inline]
    pub(crate) fn new(link: BindingLink, kind: LinkKind) -> Self {
        Linkable {
            link,
            kind,
            _brand: std::marker::PhantomData,
        }
    }

    /// The handle, for the pool that roots it from here on.
    #[inline]
    pub(crate) fn link(self) -> BindingLink {
        self.link
    }

    /// What linked the reference (#837).
    #[inline]
    pub(crate) fn kind(self) -> LinkKind {
        self.kind
    }
}

impl std::fmt::Debug for Linkable<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Linkable({:?}, {:?})", self.link, self.kind)
    }
}

/// A relinked identifier a generated macro carries (#837's second PR): an
/// identifier a generator's expansion relinked and this macro's patterns or
/// templates kept, with the record it was relinked to. A macro's host
/// payload holds them (`MacroPayload.relinks`, 4g.8, #1026; the object held
/// them until then, and keeps their count in its header),
/// key and record together, so that a `CompiledMacro` holds no word (#718)
/// and nothing has to keep two halves in step. The record is the one edge:
/// the collector traces it through the macro object's payload, for as long
/// as the macro lives, and the drain drops it with a dead macro's payload.
///
/// Opaque outside this crate, as [`BindingLink`] is, and stored only by
/// it: a safe crate makes one from a [`Carried`] a context branded
/// (`Cx::alloc_macro_with_relinks`, the one way into a macro object from
/// outside core), and reads one back as a `Carried` (`Cx::macro_relinks`).
/// The raw layer could clone one out of a live macro object,
/// as it can any word, and do nothing with it,
/// until 4g.8 moved them into the host payload table, which only core
/// reads (#1026). Raw: the desugarer's link plumbing.
#[derive(Clone, Debug, Trace)]
pub struct CarriedRelink {
    /// The spelling the identifier has in this macro, or had before the
    /// relinking that gave it that one (#887).
    #[trace(skip, reason = "a spelling")]
    spelling: Rc<str>,
    /// The scope of the expansion that relinked it.
    #[trace(skip, reason = "a scope id")]
    guard: ScopeId,
    /// The spelling the generator's template wrote.
    #[trace(skip, reason = "a spelling")]
    written: Rc<str>,
    /// The record it was relinked to.
    link: BindingLink,
}

impl CarriedRelink {
    /// A carried relink over `link`. The caller keeps the record live until
    /// a macro object holds this.
    pub(crate) fn new(
        spelling: Rc<str>,
        guard: ScopeId,
        written: Rc<str>,
        link: BindingLink,
    ) -> Self {
        CarriedRelink {
            spelling,
            guard,
            written,
            link,
        }
    }

    /// The spelling the identifier has in its macro.
    pub(crate) fn spelling(&self) -> &Rc<str> {
        &self.spelling
    }

    /// The record it was relinked to.
    pub(crate) fn link(&self) -> BindingLink {
        self.link
    }

    /// This relink beneath a context, its record branded `'gc`: the caller
    /// holds a context of that brand and the macro object that holds this
    /// is live in it. It takes the relink by value, a copy out of the
    /// macro's payload (#1026), and moves its names.
    pub(crate) fn into_branded<'gc>(self) -> Carried<'gc> {
        Carried {
            spelling: self.spelling,
            guard: self.guard,
            written: self.written,
            link: Linkable::new(self.link, LinkKind::Relinked),
        }
    }
}

/// A [`CarriedRelink`] beneath a context, its record branded as a
/// [`Linkable`] is: what `Cx::macro_relinks` answers and
/// `Cx::alloc_macro_with_relinks` takes. Raw: the desugarer's link
/// plumbing.
#[derive(Clone, Debug)]
pub struct Carried<'gc> {
    /// The spelling the identifier has in the macro.
    pub spelling: Rc<str>,
    /// The scope of the expansion that relinked it.
    pub guard: ScopeId,
    /// The spelling the generator's template wrote.
    pub written: Rc<str>,
    /// The record it was relinked to, of [`LinkKind::Relinked`].
    pub link: Linkable<'gc>,
}

impl Carried<'_> {
    /// This relink as a macro object holds it, its brand dropped: the
    /// caller stores it in a macro object beneath the context that branded
    /// it. A check build refuses an early-bound handle, which
    /// `Cx::macro_relinks` would read back as relinked: `Carried`'s fields
    /// are public, so the handle may be any a context branded.
    pub(crate) fn into_stored(self) -> CarriedRelink {
        if crate::heap::GC_CHECK && self.link.kind() != LinkKind::Relinked {
            carried_an_early_link(&self.spelling);
        }
        CarriedRelink::new(self.spelling, self.guard, self.written, self.link.link())
    }
}

/// A check build's failure: an early-bound handle stored as a macro's
/// carried relink (`Carried::into_stored`).
#[cold]
#[inline(never)]
fn carried_an_early_link(spelling: &str) -> ! {
    panic!(
        "a macro's carried relink for {spelling:?} holds an early-bound link: a macro \
         carries relinked identifiers only (#837)"
    );
}

/// A check build's failure: a read-through record read as a record of its
/// own (`Record::cell`).
#[cold]
#[inline(never)]
fn read_through_as_own() -> ! {
    panic!(
        "a read-through record read as a record of its own: its cell is its parent's \
         (`Record::resolved_cell`, #835)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::GC_CHECK;
    use crate::heap::sentinels::Sentinels;
    use crate::heap::trace::Trace as _;
    use crate::heap::trace_sentinels::{collect_from, collect_only};

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    /// A record's key is its granule's, whoever holds the granule: a
    /// record made in a swept record's granule has the swept record's key,
    /// in a check build too, where the two words differ by their stamps. So
    /// a map keyed by records (a compilation's `OperandKey::Record`, #837)
    /// is sound only while something roots every record it keys — the
    /// compilation's pool — and a test of that fails in CI's debug lane as
    /// in release (the rulings of 2026-11-03). Until 4b.10 a cell's key had
    /// the same rule, for the import aliases' table it keyed. A record is
    /// an object of the collector's blocks: its key is its address with the
    /// tag.
    #[test]
    fn a_records_key_survives_granule_reuse_and_carries_no_stamp() {
        let mut heap = Heap::new();
        let cell = BindingCell::free(&heap, n(1));
        let old = Record::new(&heap, cell);
        let key = old.key();
        assert_eq!(
            key,
            patina_gc::Address::of_word(old.0.to_word()).get() as u64 | 0b1111
        );

        collect_from(&mut heap, &[cell.0]);
        assert!(
            heap.was_swept(old.0),
            "nothing holds the record, so the collection swept it"
        );
        // A check build's quarantine holds a freed granule for two majors.
        collect_from(&mut heap, &[cell.0]);
        collect_from(&mut heap, &[cell.0]);
        let fresh = (0..1 << 16)
            .map(|_| Record::new(&heap, cell))
            .find(|fresh| fresh.key() == key)
            .expect("the granule is reused");
        assert_eq!(fresh.key(), key, "and the key with it");
        if GC_CHECK {
            assert_ne!(
                fresh.0, old.0,
                "a check build stamps the reused granule's word"
            );
        }
    }

    #[test]
    fn a_cell_is_owned_by_the_namespace_that_made_it_alone() {
        let heap = Heap::new();
        let cell = BindingCell::new_own(&heap, n(10), 5);
        assert!(cell.owned_by(&heap, 5));
        assert!(!cell.owned_by(&heap, 6));
        assert!(!cell.owned_by(&heap, 5 << 1));
        assert_eq!(cell.value(&heap), n(10));
        assert_eq!(
            heap.cell_owner(cell.0),
            n(5 << 4),
            "the owner tag leaves four bits"
        );
    }

    #[test]
    fn a_free_cell_belongs_to_no_namespace() {
        let heap = Heap::new();
        let cell = BindingCell::free(&heap, n(3));
        assert_eq!(heap.cell_owner(cell.0), n(0));
        for env_id in [1, 2, 1 << 20, (1 << 56) - 1] {
            assert!(!cell.owned_by(&heap, env_id), "env {env_id}");
        }
        assert_eq!(cell.value(&heap), n(3));
        cell.store(&heap, n(4), Site::EnvSetSlot);
        assert_eq!(cell.value(&heap), n(4));
        assert_eq!(
            heap.cell_owner(cell.0),
            n(0),
            "a store leaves the owner word"
        );
    }

    /// `store_cell` writes the value word alone, under the census site
    /// every store into a cell names, and a record reads the store through
    /// its cell. Its census site is `Site`'s, so the new `EnvRecordRepoint`
    /// is appended: the sites before it keep the indices the summary's
    /// arrays are laid out by.
    #[test]
    fn a_store_lands_in_the_cell_under_its_census_site() {
        let heap = Heap::new();
        let cell = BindingCell::new_own(&heap, n(1), 3);
        let record = Record::new(&heap, cell);
        for (site, value) in [
            (Site::EnvSetSlot, n(2)),
            (Site::EnvDefine, n(3)),
            (Site::EnvSetScoped, n(4)),
        ] {
            cell.store(&heap, value, site);
            assert_eq!(cell.value(&heap), value, "{site:?}");
            assert_eq!(record.value(&heap), value, "{site:?}");
            assert!(
                cell.owned_by(&heap, 3),
                "{site:?}: the owner word is untouched"
            );
        }

        assert_eq!(Site::ALL.len(), 17);
        for (index, site) in Site::ALL.iter().enumerate() {
            assert_eq!(*site as usize, index, "{site:?}");
        }
        assert_eq!(Site::TwContinuationDefine as usize, 15);
        assert_eq!(Site::ALL.last(), Some(&Site::EnvRecordRepoint));
        assert_eq!(Site::EnvRecordRepoint.name(), "env_record_repoint");
    }

    #[test]
    fn a_record_names_its_cell_until_it_is_repointed() {
        let heap = Heap::new();
        let own = BindingCell::new_own(&heap, n(1), 4);
        let foreign = BindingCell::new_own(&heap, n(2), 8);
        let record = Record::new(&heap, own);
        assert_eq!(heap.record_flags(record.word()), n(0), "no flags are set");
        assert_eq!(Record::from_word(record.word()), record);
        assert_eq!(record.cell(&heap), own);
        assert_eq!(record.value(&heap), n(1));

        let word = record.word();
        record.repoint(&heap, foreign);
        assert_eq!(record.word(), word, "a re-point moves no record");
        assert_eq!(record.cell(&heap), foreign);
        assert_eq!(record.value(&heap), n(2));
        assert_eq!(own.value(&heap), n(1), "the old cell is left alone");
    }

    /// A read-through record (#835) names the cell `unbound` and its parent:
    /// it answers its parent's record, and resolves to the cell that record
    /// names now, through a store into it and a re-point of it alike. A
    /// record of its own answers no parent and resolves to its own cell.
    #[test]
    fn a_read_through_record_resolves_through_its_parent() {
        let heap = Heap::new();
        let own = BindingCell::new_own(&heap, n(1), 3);
        let parent = Record::new(&heap, own);
        let unbound = BindingCell::free(&heap, TaggedValue::UNBOUND);
        let child = Record::read_through(&heap, unbound, parent);
        assert_eq!(child.held_cell(&heap), unbound, "its cell names no binding");
        assert_eq!(heap.record_flags(child.word()), n(0));

        assert_eq!(child.parent_record(&heap), Some(parent));
        assert_eq!(parent.parent_record(&heap), None);
        assert_eq!(parent.resolved_cell(&heap), own, "an own record's own cell");
        assert_eq!(child.resolved_cell(&heap), own);

        // A store through it lands in the parent's cell.
        child
            .resolved_cell(&heap)
            .store(&heap, n(5), Site::EnvSetSlot);
        assert_eq!(parent.value(&heap), n(5));

        // A re-point of the parent's record is seen through it.
        let foreign = BindingCell::new_own(&heap, n(2), 8);
        parent.repoint(&heap, foreign);
        assert_eq!(child.resolved_cell(&heap), foreign);
        assert_eq!(child.parent_record(&heap), Some(parent), "the same record");
        assert_eq!(
            unbound.value(&heap),
            TaggedValue::UNBOUND,
            "the cell that names no binding is left alone"
        );
    }

    /// A read-through record (#835) reads through its parent's record until
    /// it is adopted: then it is a record of its own over the cell it was
    /// given, flags 0, with the same word, and the parent's record and cell
    /// are left alone.
    #[test]
    fn a_read_through_record_reads_through_until_it_is_adopted() {
        let heap = Heap::new();
        let parents = BindingCell::new_own(&heap, n(1), 3);
        let parent = Record::new(&heap, parents);
        let unbound = BindingCell::free(&heap, TaggedValue::UNBOUND);
        let child = Record::read_through(&heap, unbound, parent);
        let word = child.word();
        assert_eq!(child.parent_record(&heap), Some(parent));
        assert_eq!(child.resolved_cell(&heap), parents);
        parents.store(&heap, n(2), Site::EnvDefine);
        assert_eq!(child.resolved_cell(&heap).value(&heap), n(2));

        let own = BindingCell::new_own(&heap, n(9), 4);
        child.adopt(&heap, own);
        assert_eq!(child.word(), word, "an adoption moves no record");
        assert!(child.is_own(&heap), "it reads through nothing");
        assert_eq!(child.parent_record(&heap), None);
        assert_eq!(child.cell(&heap), own, "read as a record of its own");
        assert_eq!(child.resolved_cell(&heap), own);
        assert_eq!(child.value(&heap), n(9));
        assert_eq!(parent.cell(&heap), parents, "the parent's record stays");
        assert_eq!(parents.value(&heap), n(2), "and so does its cell");
        assert_eq!(unbound.value(&heap), TaggedValue::UNBOUND);
    }

    /// A read-through record's own cell names no binding: a check build
    /// refuses to read it as a record of its own (#835), and a plain release
    /// build reads the `UNBOUND` marker, never a stale value.
    #[test]
    fn a_read_through_record_read_as_its_own_is_refused_in_a_check_build() {
        let heap = Heap::new();
        let own = BindingCell::new_own(&heap, n(1), 3);
        let parent = Record::new(&heap, own);
        let unbound = BindingCell::free(&heap, TaggedValue::UNBOUND);
        let child = Record::read_through(&heap, unbound, parent);
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| child.cell(&heap)));
        if GC_CHECK {
            let payload = read.expect_err("a check build refuses the read");
            let message = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|m| m.to_string()))
                .unwrap_or_default();
            assert!(
                message.contains("a read-through record read as a record of its own"),
                "{message}"
            );
        } else {
            let cell = read.expect("a plain release build reads its cell");
            assert_eq!(cell, unbound);
            assert_eq!(cell.value(&heap), TaggedValue::UNBOUND);
        }
    }

    /// A record's derived trace pins its word, and the collector marks
    /// record → cell → value transitively, with no trace code of its own;
    /// a cell's trace keeps its value the same way.
    #[test]
    fn a_record_keeps_its_cell_and_the_cell_its_value() {
        let mut heap = Heap::new();
        let mut s = Sentinels::new(&heap);
        let value = s.pair(&heap, "a record's cell's value");
        let cell = BindingCell::new_own(&heap, value, 2);
        let record = Record::new(&heap, cell);
        collect_only(&mut heap, |visitor| record.trace(visitor));
        s.assert_survived(&heap);
        assert_eq!(record.value(&heap), value);

        let mut s = Sentinels::new(&heap);
        let value = s.vector(&heap, "a free cell's value");
        let free = BindingCell::free(&heap, value);
        collect_only(&mut heap, |visitor| free.trace(visitor));
        s.assert_survived(&heap);
        assert_eq!(free.value(&heap), value);
    }

    /// The stale-reference check (#621) guards every access: a store into a
    /// freed cell, or a re-point of a freed record, panics in a check build.
    /// Their granules move a generation when they are freed (5b.1 PR 3), so
    /// the block side's stamp check refuses them.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "so the object it was made for has been freed")]
    fn a_store_into_a_freed_cell_is_refused_in_a_check_build() {
        let mut heap = Heap::new();
        let cell = BindingCell::new_own(&heap, n(1), 2);
        collect_from(&mut heap, &[]);
        cell.store(&heap, n(2), Site::EnvSetSlot);
    }

    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "so the object it was made for has been freed")]
    fn a_repoint_of_a_freed_record_is_refused_in_a_check_build() {
        let mut heap = Heap::new();
        let cell = BindingCell::free(&heap, n(1));
        let record = Record::new(&heap, cell);
        collect_from(&mut heap, &[cell.0]);
        record.repoint(&heap, cell);
    }

    /// A link's write stores into its record's cell, which every name over
    /// the cell then reads, and refuses a cell holding `UNBOUND`, storing
    /// nothing (#837): the tree-walker's linked `set!` reports that as an
    /// unbound variable.
    #[test]
    fn a_links_write_stores_into_its_records_cell_unless_unbound() {
        let heap = Heap::new();
        let cell = BindingCell::new_own(&heap, n(1), 2);
        let link = BindingLink::new(Record::new(&heap, cell));
        assert!(link.assign(&heap, n(5)));
        assert_eq!(cell.value(&heap), n(5), "the cell holds the store");
        assert_eq!(link.value(&heap), Some(n(5)));

        let unbound = BindingCell::free(&heap, TaggedValue::UNBOUND);
        let link = BindingLink::new(Record::new(&heap, unbound));
        assert!(!link.assign(&heap, n(6)), "no store binds a variable");
        assert_eq!(unbound.value(&heap), TaggedValue::UNBOUND, "nothing stored");
        assert_eq!(link.value(&heap), None);
    }
}
