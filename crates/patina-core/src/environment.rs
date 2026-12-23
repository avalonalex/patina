use crate::Trace;
use crate::binding_record::{BindingCell, BindingLink, Record};
use crate::census::Site;
use crate::heap::{ExternalBytes, Heap, HeapCell, SharedHeap};
use crate::introduced::{Defined, IntroducedGlobals, Recorded};
use crate::placeholder_store::{PlaceholderHandle, PlaceholderStore, StoreKind};
use crate::scope::{ScopeId, ScopeSet};
use crate::scope_index::{FRAME_INDEX_ABOVE, INDEX_ABOVE, ScopeIndex};
use crate::scope_resolve::AmbiguousReference;
use crate::tagged_value::TaggedValue;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::cell::{Cell, OnceCell, Ref, RefCell, RefMut};
use std::collections::hash_map::Entry;
use std::mem::size_of;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A binding with its associated scope set
/// Used for scope-based hygiene lookup
#[derive(Debug, Clone)]
pub struct ScopedBinding {
    pub scopes: ScopeSet,
    /// Internal storage uses TaggedValue for efficiency
    pub(crate) tagged_value: TaggedValue,
    /// Whether a name-only lookup may fall back to this binding: false for a
    /// macro-introduced parameter, true for a macro-introduced definition.
    /// `define_scoped_definition` is where that difference is decided and
    /// explained.
    pub(crate) visible_by_name: bool,
    /// Whether the environment's trace holds the binding weakly (5c.9,
    /// #1055): a namespace's binding that only scopes reach, a definition a
    /// macro introduced or a splicing keyword. A collection drops it once no
    /// link names its record and nothing live carries its introducing scope
    /// (`introduced.rs`, whose rule for the VM's renamed globals this is).
    /// Never set in a frame, whose bindings live as long as it does, nor on a
    /// name-visible definition, which its bare name reaches.
    pub(crate) weak: bool,
}

impl Trace for ScopedBinding {
    #[inline]
    fn trace<V: crate::heap::gc::SlotVisitor + ?Sized>(&self, visitor: &mut V) {
        let ScopedBinding {
            // A binder's set, which reaches nothing by itself: reported as a
            // reference's is (`walks::carried`), it would keep its own
            // binding.
            scopes,
            tagged_value,
            // A flag.
            visible_by_name: _,
            weak,
        } = self;
        if *weak {
            crate::heap::walks::introduced(visitor, scopes.introducing_scope(), *tagged_value);
        } else {
            tagged_value.trace(visitor);
        }
    }
}

/// The bindings of one name in one environment: one per scope set it is bound
/// at, which is one in all but the rare shadowing case. Inline, so binding a
/// macro-introduced parameter does not allocate a `Vec` per call.
type ScopedBindingList = SmallVec<[ScopedBinding; 1]>;

/// What a spelling's list of scoped bindings holds outside its entry in the
/// table: its buffer at capacity, once it has spilled out of line, as a
/// namespace charges it ([`NamespaceCharge`]). Nothing while it is inline.
fn list_bytes(list: &ScopedBindingList) -> usize {
    if list.spilled() {
        list.capacity() * size_of::<ScopedBinding>()
    } else {
        0
    }
}

/// The value a slot's or a scoped entry's `word` stands for: in a namespace
/// (`step` is its borrow, `Some` exactly for a namespace, from `read_step`)
/// what the word's record's cell holds (#834); in a frame, the word itself.
#[inline(always)]
fn resolve(step: Option<&Heap>, word: TaggedValue) -> TaggedValue {
    step.map_or(word, |heap| Record::from_word(word).value(heap))
}

/// Write `value` into the binding a scoped entry is: in a namespace (`step`
/// is its mutable borrow, from `write_step`) a store into the cell the
/// entry's record names, logged at `site` with the cell as holder, as every
/// store into a cell is (#834); in a frame, the entry's word itself, off the
/// heap, logged at `site` with no holder where `log_frame` says so. Only
/// [`Environment::set`]'s by-name step logs a frame's entry; the scoped
/// assignments write it unlogged, as they did before #834.
#[inline]
fn write_entry(
    step: Option<&mut Heap>,
    entry: &mut ScopedBinding,
    value: TaggedValue,
    site: Site,
    log_frame: bool,
) {
    match step {
        Some(heap) => {
            let cell = Record::from_word(entry.tagged_value).cell(heap);
            cell.store(heap, value, site);
        }
        None => {
            if log_frame {
                crate::census::store(site, None, value);
            }
            entry.tagged_value = value;
        }
    }
}

/// The scoped bindings of one environment, plus the one fact a lookup needs
/// before it is worth searching them.
///
/// The flag exists because the map is almost never empty and almost never
/// relevant: every lambda application binds each parameter here as well as by
/// name (`define_with_scopes`), so a `get` walking a parent chain would hash
/// the name a second time on every frame only to find that none of those
/// parameters is a *definition*. Only `define_scoped_definition` sets the
/// flag, so a frame holding parameters alone answers in one bool load.
///
/// Derefs to the map, so the accessors that only read it are unchanged.
///
/// Whether the table holds a name-visible binding is *not* recorded here but
/// on the environment, as `has_visible_scoped`: that question is asked of
/// every frame a name lookup walks past, and answering it from a field beside
/// the map would cost a `RefCell` borrow per frame to learn there is nothing
/// there. One copy of the fact, in one place, with `insert_scoped` its only
/// writer — two would be a way for a lookup to miss a binding a scoped
/// resolution still finds, which is the shape of triage families 36 and 38.
#[derive(Debug, Default, Trace)]
struct ScopedTable {
    map: FxHashMap<Rc<str>, ScopedBindingList>,
}

impl std::ops::Deref for ScopedTable {
    type Target = FxHashMap<Rc<str>, ScopedBindingList>;
    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl std::ops::DerefMut for ScopedTable {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.map
    }
}

/// Why a scoped assignment did not happen.
///
/// Two outcomes, kept apart because they call for different diagnostics and
/// because collapsing them is how an ambiguous `set!` came to be reported as
/// an undefined variable. `Undefined` means no binding of the name is
/// reachable; `Ambiguous` means two are and set-of-scopes resolution does not
/// determine which, so nothing was written.
#[derive(Debug)]
pub enum ScopedSetError {
    /// No binding of this name was reachable. Carries the name.
    Undefined(String),
    /// The reference names two bindings, neither containing the other. No cell
    /// was changed.
    Ambiguous(Box<AmbiguousReference>),
}

impl std::fmt::Display for ScopedSetError {
    /// Both arms render a sentence. `Undefined` used to render the bare name,
    /// which reads as a diagnostic only to a caller that already knows what
    /// the string is — and the caller that matches the variant, rather than
    /// formatting it, does not need it at all.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScopedSetError::Undefined(name) => write!(f, "undefined variable: {name}"),
            ScopedSetError::Ambiguous(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ScopedSetError {
    /// The ambiguity is a real error in its own right and is reported
    /// verbatim by [`Display`], so it is also the source. `Undefined` carries
    /// a name rather than an error and has none.
    ///
    /// [`Display`]: std::fmt::Display
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ScopedSetError::Undefined(_) => None,
            ScopedSetError::Ambiguous(e) => Some(e.as_ref()),
        }
    }
}

/// Visit each of `items`, a list of bindings in the order they were made,
/// that can be a candidate for `reference`: newest first, which is the order
/// [`resolve_index`] wants within one environment, with its position and
/// whether it is one.
///
/// Without an index that is every item. With one, it is the items
/// [`ScopeIndex::candidates`] names, which include every candidate, so a
/// caller that keeps the candidates keeps the same ones in the same order
/// either way, and every answer the rule gives — which binding wins, a tie,
/// an ambiguity and the order its rivals are reported in — is the same.
///
/// [`resolve_index`]: crate::scope_resolve::resolve_index
pub(crate) fn visit_candidates<T>(
    items: &[T],
    scopes: impl Fn(&T) -> &ScopeSet,
    index: Option<&ScopeIndex>,
    reference: &ScopeSet,
    mut f: impl FnMut(usize, &T, bool),
) {
    let mut visit = |position: usize| {
        let item = &items[position];
        f(
            position,
            item,
            crate::scope_resolve::is_candidate(scopes(item), reference),
        );
    };
    match index {
        Some(index) => {
            for position in index.candidates(reference) {
                visit(position as usize);
            }
        }
        None => {
            for position in (0..items.len()).rev() {
                visit(position);
            }
        }
    }
}

/// Simple (non-scoped) binding storage: an append-only list of slots, each
/// holding its own name, with a hash index built only for large environments.
///
/// Slots are append-only: a binding's slot never moves or disappears once
/// created, and redefining a name keeps its slot (below). The VM's link
/// tables rest on this invariant: a unit links each binding's record once,
/// at load, and reads and writes through that word for the unit's life
/// (`LinkTable::link_in`, #836), so every mutation must go through these
/// methods.
///
/// Nearly every environment the tree-walker builds is a frame of one or two
/// bindings — a CPS `LetVal` temporary, a lambda's parameters — and it builds
/// several per procedure call. A `HashMap` charges such a frame a table
/// allocation for its first binding and a hash for every lookup, which is
/// most of what the frame costs. So a small frame lives inline and is scanned
/// linearly, and the index is built only when one grows past `LINEAR_MAX`:
/// in practice the global environment and the per-library environments, the
/// ones where a linear scan would actually be the wrong shape.
///
/// In a namespace a slot's word is the binding's record (`binding_record.rs`,
/// #834), and a definition or an import changes what the record names,
/// never the slot's word: `define_record` and `bind_cell` re-point, so the
/// record a VM link table links names the binding for the namespace's life.
/// In a frame a slot's word is the value, or `TaggedValue::IMPORTED`.
#[derive(Debug, Default, Trace)]
struct Bindings {
    /// The bindings in slot order: a name's slot *is* its index here. One
    /// vector rather than parallel name and value vectors, so there is no
    /// length invariant for `read_slot` to index past and no second
    /// allocation when a frame outgrows its inline capacity. In a namespace
    /// each word is the binding's record; in a frame, the value, or
    /// `TaggedValue::IMPORTED`.
    slots: SmallVec<[(Rc<str>, TaggedValue); 3]>,
    /// name → slot, present only above `LINEAR_MAX` entries.
    #[trace(skip, reason = "name → slot number; the values are in `slots`")]
    index: Option<Box<FxHashMap<Rc<str>, u32>>>,
}

/// Frames up to this many bindings are searched linearly, without a hash index.
const LINEAR_MAX: usize = 8;

/// What [`Bindings::insert`] did.
struct Inserted {
    /// The slot written.
    slot: u32,
    /// Whether it held a frame's import marker before.
    was_imported: bool,
    /// When the slot vector or the index reallocated to take it, what the
    /// two held before ([`Bindings::heap_bytes`]): a namespace recharges,
    /// and a frame charged this epoch is charged the growth (#991, 4f.6b).
    /// Measured only where a table reallocates: for every frame, stamped or
    /// not, since asking first whether the frame has a stamp put a load and
    /// a compare on every insert, the fast path's included, and cost a
    /// tree-walker `fib` 0.5% instructions, where the measurement at a
    /// reallocation costs it 0.06% (4f.6b's review round).
    grew_from: Option<usize>,
}

/// Does a stored binding name match the name being looked up?
///
/// The address check is the point. The CPS transform gives a `let`-bound
/// temporary and every reference to it the *same* `Rc<str>`, and the
/// evaluator binds and looks up through that symbol, so on the hot path the
/// two `&str`s are the same slice and an address comparison settles it
/// without touching the bytes. Names that reach here from different symbols —
/// a global, say — fall through to the byte comparison and are unaffected.
#[inline]
fn name_matches(candidate: &str, name: &str) -> bool {
    (std::ptr::eq(candidate.as_ptr(), name.as_ptr()) && candidate.len() == name.len())
        || candidate == name
}

impl Bindings {
    fn slot_of(&self, name: &str) -> Option<u32> {
        match &self.index {
            Some(index) => index.get(name).copied(),
            None => self
                .slots
                .iter()
                .position(|(n, _)| name_matches(n, name))
                .map(|i| i as u32),
        }
    }

    /// What the slot holds: in a namespace, the binding's record; in a
    /// frame, the value, or `TaggedValue::IMPORTED` for an import. Neither a
    /// record nor the marker is a value. Only `Environment`'s resolving
    /// reads call this; there is deliberately no by-name `get` here, so
    /// nothing can read around them.
    fn read_slot(&self, slot: u32) -> TaggedValue {
        self.slots[slot as usize].1
    }

    fn write_slot(&mut self, slot: u32, value: TaggedValue) {
        self.slots[slot as usize].1 = value;
    }

    /// Define semantics: overwrite the existing slot or append a new one. A
    /// frame's; a namespace never overwrites a slot's word (`append`).
    ///
    /// Reports the slot, whether what it overwrote was a frame's import
    /// marker — in which case the caller has an entry of `frame_imports` to
    /// drop — and whether a table reallocated to make room, which a
    /// namespace charges (`NamespaceCharge`). Both asked here rather than of
    /// a side table or of the environment, so the frames the tree-walker
    /// builds by the million pay a compare for each and nothing else.
    fn insert(&mut self, name: Rc<str>, value: TaggedValue) -> Inserted {
        // A fresh frame is the common case on the tree-walker's hot path —
        // one is built per `let`-bound temporary and per call — and it has
        // nothing to search, no index (one exists only past `LINEAR_MAX`)
        // and room inline, so nothing reallocates.
        if self.slots.is_empty() {
            self.slots.push((name, value));
            return Inserted {
                slot: 0,
                was_imported: false,
                grew_from: None,
            };
        }
        if let Some(slot) = self.slot_of(&name) {
            let old = std::mem::replace(&mut self.slots[slot as usize].1, value);
            return Inserted {
                slot,
                was_imported: old == TaggedValue::IMPORTED,
                grew_from: None,
            };
        }
        self.append(name, value)
    }

    /// Append a slot for `name`, which has none: [`insert`](Self::insert)'s
    /// append half, and a namespace's fresh name, which is hashed once
    /// (#834). A namespace never overwrites a slot's word, so its records
    /// stay in their slots for its life, which the VM's link tables rest on
    /// (#836).
    fn append(&mut self, name: Rc<str>, value: TaggedValue) -> Inserted {
        debug_assert!(
            self.slot_of(&name).is_none(),
            "`append` of `{name}`, which has a slot"
        );
        let slot = self.slots.len() as u32;
        // A full vector reallocates to take one more, and so does a full
        // table (`capacity` counts the room left), or one about to be built:
        // what the two held before is measured there, and only there.
        let full = self.slots.len() == self.slots.capacity()
            || match &self.index {
                Some(index) => index.len() == index.capacity(),
                None => slot as usize + 1 > LINEAR_MAX,
            };
        let grew_from = full.then(|| self.heap_bytes());
        match &mut self.index {
            Some(index) => {
                index.insert(Rc::clone(&name), slot);
            }
            // Cross into indexed form *after* pushing, so the new name is in
            // the table the index is built from. `>` rather than `>=`: the
            // index appears on the binding that takes the frame past
            // `LINEAR_MAX`, and `linear_and_indexed_frames_agree_on_slots`
            // pins that the two forms answer alike either side of it.
            None if slot as usize + 1 > LINEAR_MAX => {
                self.slots.push((name, value));
                let mut index = FxHashMap::default();
                index.reserve(self.slots.len());
                for (i, (n, _)) in self.slots.iter().enumerate() {
                    index.insert(Rc::clone(n), i as u32);
                }
                self.index = Some(Box::new(index));
                return Inserted {
                    slot,
                    was_imported: false,
                    grew_from,
                };
            }
            None => {}
        }
        self.slots.push((name, value));
        Inserted {
            slot,
            was_imported: false,
            grew_from,
        }
    }

    /// What these bindings hold outside the frame (#991): the slots' buffer
    /// once spilled, at capacity, and the index. A frame's terms of
    /// [`Environment::frame_bytes`], which calls this, and what a frame's
    /// growth is measured by (`Inserted::grew_from`). Every field is named,
    /// so a new one does not compile here until it says whether it counts.
    ///
    /// Inline: marking sizes every captured frame it reaches through
    /// `frame_bytes`, and out of line this call cost the 400,000-deep `let`
    /// recursion (#986's shape) about 10% of its pause (4f.6b's review
    /// round).
    #[inline]
    fn heap_bytes(&self) -> usize {
        let Bindings { slots, index } = self;
        let mut bytes = 0;
        if slots.spilled() {
            bytes += slots.capacity() * size_of::<(Rc<str>, TaggedValue)>();
        }
        if let Some(index) = index {
            bytes += size_of::<FxHashMap<Rc<str>, u32>>()
                + hash_table_bytes::<Rc<str>, u32>(index.capacity());
        }
        bytes
    }

    /// Every bound name, in slot order.
    fn names(&self) -> impl Iterator<Item = &Rc<str>> {
        self.slots.iter().map(|(n, _)| n)
    }
}

/// Which location a name reaches by its by-name view — [`Environment::get`]'s
/// answer as a place rather than as what the place holds.
///
/// Two environments mean one binding by a name exactly when these are equal,
/// which a comparison of values cannot say: two variables that are both `0`
/// are two bindings. Comparable across environments because an import is the
/// exporting library's location, a cell its record and the importer's name
/// (`binding_record.rs`, #834): a name imported twice, by any routes and
/// under any import sets, is one `Cell`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingLocation {
    /// A frame's own plain binding: the frame's id, and its slot there.
    Slot(u64, u32),
    /// The name-only view of a definition a macro introduced in a frame:
    /// the frame, its spelling there, and its place among that spelling's
    /// scoped bindings.
    Scoped(u64, Rc<str>, usize),
    /// A cell, by its word: a namespace's binding (a slot or a scoped entry,
    /// own or imported) and any frame's import. An identity within one
    /// form's desugaring, beneath a context, and never held across a
    /// collection: the word of a cell made in a swept cell's slot may be the
    /// same (the rulings of 2026-11-03).
    Cell(u64),
}

/// Where [`Environment::get`]'s walk finds a name, in the form a caller
/// needs (#837): [`Environment::binding_location`] takes the location from
/// it, and an early-bound reference the record (`Cx::early_link`). One walk,
/// so the two cannot disagree on which binding a name reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BindingHit {
    /// A namespace slot's or scoped entry's record: its own binding or an
    /// import, never a placeholder or a read-through record, neither of
    /// which is in a slot or an entry.
    Record(Record),
    /// A frame's import: the exporter's cell, with no record over it here.
    FrameImport(BindingCell),
    /// A frame's own slot, or the name-only view of a definition a macro
    /// introduced in a frame.
    Frame(BindingLocation),
}

impl BindingHit {
    /// The location this hit is, as `binding_location` names it: a
    /// record's cell, read under a shared borrow of `heap` with `env`'s
    /// debug check that `heap` is the one its values live on (`env` is the
    /// environment whose walk found the hit, on the same heap as the
    /// namespace that holds the record); a frame's import's cell; a frame's
    /// own place, neither of which borrows the heap.
    fn location(self, env: &Environment, heap: &HeapCell) -> BindingLocation {
        match self {
            BindingHit::Record(record) => record.cell(&env.borrow_read(heap)).location(),
            BindingHit::FrameImport(cell) => cell.location(),
            BindingHit::Frame(location) => location,
        }
    }
}

/// One macro-introduced top-level definition's record, as
/// [`Environment::introduced_records`] answers it: raw, for 5c and the
/// tests (#834).
#[derive(Debug, Clone)]
pub struct IntroducedRecord {
    /// The scope set it was introduced at, its identity.
    pub identity: ScopeSet,
    /// `identity.introducing_scope()`: the scope of the expansion that
    /// introduced it (ruling D9).
    pub scope: Option<ScopeId>,
    /// What its cell holds now.
    pub value: TaggedValue,
    /// The record's identity: its word less a check build's stamp.
    pub record: u64,
}

/// How a top-level definition a macro introduced is held, which is what a
/// relinked mention of it has to name ([`RelinkTarget::Introduced`]) — see
/// [`Environment::introduced_definition`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntroducedDefinition {
    /// The VM's: renamed to this global, a plain binding of the root.
    Renamed(Rc<str>),
    /// The tree-walker's: filed under this scope set, its identity.
    Scoped(ScopeSet),
}

/// How a relinked mention's target is named (#837's second PR): what the
/// desugarer's relinking found the mention to mean in its macro's
/// definition environment, for `Environment::relink_record` to answer
/// with a record. Raw: the desugarer's and the backends' link plumbing.
#[derive(Debug, Clone, Copy)]
pub enum RelinkTarget<'a> {
    /// What the name alone reaches in the macro's environment.
    ByName,
    /// The definition a macro introduced that the mention's scopes select,
    /// as [`Environment::introduced_definition`] found it. Asked of the
    /// definition environment's root, which holds it.
    Introduced(&'a IntroducedDefinition),
    /// The scoped keyword at exactly these scopes. Asked of the
    /// environment [`Environment::scoped_macro_binding`] found it in.
    ScopedKeyword(&'a ScopeSet),
}

/// The tables that nearly only a global or a library environment fills, kept
/// out of line so that the environments which never do — and the tree-walker
/// builds one per call and per `let`-bound temporary — do not carry them. A
/// frame comes to have them when it binds more than [`FRAME_INDEX_ABOVE`]
/// scoped bindings of one spelling (`scoped_index`). `Environment::rare`
/// has the measurement.
/// [`Environment::rare`]'s cell, whose drop hands the tables, where there
/// are any, to a function out of line (#936). Every tree-walker frame is
/// dropped, and none has tables, so a frame's drop should be a load and a
/// test. As a plain `OnceCell<Box<RareTables>>` its drop glue inlines the
/// tables' own, which LLVM placed out of line or in it as the crate's code
/// was partitioned: a module added elsewhere in core (#919) grew it from 88
/// to 668 bytes, and the tree-walker's calls 0.35% in instructions.
#[derive(Debug, Default)]
struct RareCell(std::mem::ManuallyDrop<OnceCell<Box<RareTables>>>);

impl RareCell {
    fn new(cell: OnceCell<Box<RareTables>>) -> Self {
        RareCell(std::mem::ManuallyDrop::new(cell))
    }
}

impl std::ops::Deref for RareCell {
    type Target = OnceCell<Box<RareTables>>;
    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for RareCell {
    #[inline(always)]
    fn drop(&mut self) {
        // SAFETY: the cell is taken once, here, and never read after.
        let cell = unsafe { std::mem::ManuallyDrop::take(&mut self.0) };
        if let Some(tables) = cell.into_inner() {
            drop_rare_tables(tables);
        }
    }
}

/// The tables' drop, out of line, for [`RareCell`]'s.
#[cold]
#[inline(never)]
fn drop_rare_tables(tables: Box<RareTables>) {
    drop(tables);
}

impl Trace for RareCell {
    fn trace<V: crate::heap::gc::SlotVisitor + ?Sized>(&self, visitor: &mut V) {
        self.0.trace(visitor);
    }
}

#[derive(Debug, Default, Trace)]
struct RareTables {
    /// The macro-introduced top-level definitions compiled so far that are
    /// still in reach: for each spelling, the scope sets it was introduced at
    /// and the global each was renamed to, and each such global's record,
    /// which is in no slot and is held weakly (`introduced.rs`; 5c.9, #1055).
    ///
    /// The identities are read at *compile* time and never on a lookup path, which is what makes
    /// a plain table acceptable here where `Environment`'s side tables carry a
    /// `Cell<bool>` guard. The VM's `alpha_rename` runs once per top-level
    /// form and its frames come from that form alone, so without this a
    /// reference in a later form has no candidate to resolve against,
    /// degrades to its bare spelling, and is answered by whatever the name
    /// means at run time — a user's global of that spelling, or once the
    /// bare-name alias the VM installed. That is Larceny triage family 40,
    /// and in the assignment direction it silently wrote a macro's private
    /// state onto a user's variable.
    ///
    /// Recorded by the VM's `compile_pipeline`, into the environment a form
    /// is compiled in: a namespace of either kind, a host namespace included
    /// (#835). Nothing asserts which. `introduced_global`
    /// and `for_each_introduced_candidate` read this environment's table
    /// alone; `has_introduced_definition` reads its root's, which for a host
    /// form is the global namespace's (the owner's ruling (c) of 2026-11-07
    /// on #835's question 3 moved only the import lookup to the nearest
    /// namespace).
    introduced_global_names: RefCell<IntroducedGlobals>,
    /// For each spelling with more than [`INDEX_ABOVE`] scoped bindings here,
    /// where among them a reference should look: positions in that
    /// spelling's list in `scoped_bindings`, by scope ([`ScopeIndex`], #613).
    ///
    /// Here, rather than beside the list it indexes, because of what that
    /// list's entry costs. Every frame the tree-walker builds holds a scoped
    /// table of those entries, counted by `frame_bytes` (#991) when a
    /// closure or a capture holds it, so a word more per entry would be paid
    /// by every call. Which lists are indexed is [`Environment::indexes`]'s:
    /// a namespace's, of either kind, past [`INDEX_ABOVE`], a frame's past
    /// [`FRAME_INDEX_ABOVE`]. `insert_scoped`, the one writer of the lists,
    /// is the one writer of these, and `scoped_index` checks that an index
    /// covers its list.
    #[trace(
        skip,
        reason = "positions in `scoped_bindings`, which is traced in full"
    )]
    scoped_index: RefCell<FxHashMap<Rc<str>, ScopeIndex>>,
    /// For a frame, per slot, the cell an import names; the slot holds
    /// `TaggedValue::IMPORTED`. Indexed by slot, grown on demand: `None`, or
    /// a slot past the end, is the frame's own binding, which nearly every
    /// slot of nearly every frame is. Never filled in a namespace, whose
    /// slot words are records (#834, ruling D5/D6).
    ///
    /// Reads never ask whether this table exists: an imported slot announces
    /// itself by its marker, so the read path pays one compare, and so does
    /// the one writer that must drop an entry — `define` over an import.
    frame_imports: RefCell<Vec<Option<BindingCell>>>,
    /// This environment's mutable specifier, made the first time one was
    /// asked for ([`Environment::mutable_specifier`]) and handed out after
    /// that: `(interaction-environment)` answers one object, as chibi,
    /// Gauche and Chez do. A heap value held like a binding's, so it lives
    /// exactly as long as the bindings do: while this environment is traced.
    specifier: Cell<Option<TaggedValue>>,
    /// What this environment has charged the heap's external bytes for its
    /// tables, when it is a namespace ([`NamespaceCharge`]); `None` for every
    /// other environment that comes to hold one of these tables.
    #[trace(skip, reason = "a count of bytes and a handle to the heap's account")]
    namespace: Option<NamespaceCharge>,
    /// A host namespace's read-through records ([`ReadThrough`], #835), made
    /// the first time a linker asks for one: never in another kind. One
    /// pointer wide either way.
    read_through: OnceCell<Box<RefCell<ReadThrough>>>,
    /// A namespace's weak entries (#836, R1, R7): a parentless namespace's
    /// placeholders, or a host namespace's read-through records over a
    /// parent placeholder, in a store made the first time a linker asks for
    /// one and listed on the heap's `PlaceholderList`; never in a frame. The
    /// handle takes the store off the list when this namespace drops (M2).
    /// The store counts and charges its own (`placeholder_store.rs`).
    #[trace(
        skip,
        reason = "weak (R1, R7, #836): a link table marks an entry, and the sweep's pass drops each it did not"
    )]
    placeholders: OnceCell<PlaceholderHandle>,
}

/// A host namespace's read-through records (#835): for each name its parent
/// binds in a slot that a linker asked for ([`Environment::link_record`]),
/// its child record over the parent's, and the one cell they all name, which
/// holds `TaggedValue::UNBOUND`. At most one per name the parent binds, so
/// they are bounded by the parent's bindings. A define or an import of the
/// name here adopts its record and takes it out of this table. Dies with the
/// host namespace: nothing else holds the table, and the parent's records do
/// not name their children.
///
/// These are the strong children. A child over a parent's placeholder, made
/// for a name the parent did not bind (R7, #836), is weak, and lives in the
/// host namespace's placeholder store instead (`RareTables::placeholders`),
/// though it names this table's `unbound` cell. A link of its name once the
/// parent binds it promotes it here, out of the store, so a name has one
/// child across the two.
#[derive(Debug, Trace)]
struct ReadThrough {
    /// The free cell every record here names, which holds `UNBOUND`.
    unbound: BindingCell,
    /// Each name's read-through record, keyed by the parent's slot name,
    /// shared.
    records: FxHashMap<Rc<str>, Record>,
}

/// A spelling [`Environment::link_record`] links (#836). The store that
/// holds a placeholder made for it holds the name in an `Rc`: a caller that
/// has the spelling in one, as a link table has each of its names, shares
/// it, and a bare `str`, as the tests pass, is copied into a new one.
pub(crate) trait Spelling: AsRef<str> {
    /// The spelling in an `Rc`: the caller's own, shared, or a copy.
    fn shared(&self) -> Rc<str>;
}

impl Spelling for str {
    #[inline]
    fn shared(&self) -> Rc<str> {
        Rc::from(self)
    }
}

impl Spelling for Rc<str> {
    #[inline]
    fn shared(&self) -> Rc<str> {
        Rc::clone(self)
    }
}

/// Where a record a define or an import adopts was counted until then
/// (`Environment::take_adoptable`, #835, #836).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Adopted {
    /// A host namespace's strong read-through record, from [`ReadThrough`]:
    /// counted on the namespace's charge since it was made.
    Counted,
    /// A placeholder, or a host namespace's weak read-through record, from
    /// the namespace's placeholder store, which has let go of its count: the
    /// namespace counts it from now on.
    FromStore,
}

impl Adopted {
    /// The records the adopting namespace counts now.
    #[inline]
    fn records(self) -> usize {
        match self {
            Adopted::Counted => 0,
            Adopted::FromStore => 1,
        }
    }
}

/// A check build's failure: a namespace slot given a placeholder or a
/// read-through record (`Environment::append_slot`, Rule 1, #836).
#[cold]
#[inline(never)]
fn flagged_record_in_a_slot(name: &str) -> ! {
    panic!(
        "a slot for {name:?} given a placeholder or a read-through record: a record in a slot has \
         flags 0, or the sweep's pass could drop it (#836)"
    )
}

/// The external bytes (`heap/account.rs`, GC_PRD §15) a namespace has charged
/// for its tables, given back when it drops (#615).
///
/// **A namespace is an environment of either namespace kind** ([`Kind`]): a
/// parentless one ([`Environment::with_heap`]) — the global environment, a
/// library's, and the ones `environment`, `scheme-report-environment` and
/// `null-environment` build — or a host namespace
/// (`Heap::new_host_namespace`, #835), whose parent is the global one and
/// which charges the same account. Their tables are Rust allocations the
/// trigger would otherwise not see: an `(environment '(scheme base))` holds
/// about 32 KB in them (about
/// 40 KB until #834 took out its import links and owners) and costs the heap
/// one specifier slot, so a loop of those piled up 2.9 GiB of dead
/// namespaces between collections. A frame ([`Environment::child_frame`])
/// is never one: the tree-walker builds one per call and per `let`-bound
/// temporary, and what its bindings hold is short-lived and small, so its
/// path does as little of the measuring as it can. A scoped binding — the
/// tree-walker binds a call's parameters under their scopes — asks
/// [`Environment::is_namespace`] before it reads a table's capacity,
/// and a frame reads none. A plain binding compares the slot vector's
/// length with its capacity, except a fresh frame's first, which compares
/// nothing; and when a frame's vector spills or its index grows, one load
/// finds that it has no charge to settle. VM frames are registers and are
/// not environments at all.
///
/// **What is counted** ([`Environment::table_bytes`]): the environment and
/// its out-of-line tables' box; every table's own buffer at its capacity —
/// the slot vector once it is out of line, the name index, the scoped
/// table, the table of introduced globals and the table of the scoped
/// bindings' indexes, a host namespace's table of read-through records
/// (#835), whose keys are its parent's slot names and are counted there,
/// and a frame's import cells, which a namespace never has; the name of
/// each slot, an `Rc<str>` of two counts and its bytes,
/// counted whether or not something else shares it (an `environment` built
/// by import has a fresh name for each of its several hundred bindings,
/// which are most of what it holds); and each spelling's own buffers, which
/// a macro that introduces a definition grows by an entry at every
/// expansion (#833): its list of scoped bindings once spilled out of line,
/// that list's index ([`ScopeIndex`]: its heads map and its previous
/// vector), and its introduced globals' identities and their boxed index.
/// The tree-walker fills the lists and their indexes, the VM the
/// identities. Not counted: what an entry owns beyond its place in its
/// buffer — a scope set's spilled part, a scoped binding's name, and a name
/// another table shares, as each identity's renamed global is its slot's
/// name — and the values, which live in the arenas and are
/// charged there, as are the binding records and cells (#834): each an
/// object charged in the live bytes and never here. An
/// estimate, then, of the tables a namespace fills by
/// the hundred, and close for those: allocator overhead is not modelled.
/// Outside any namespace, and so not counted here: the VM's code units and
/// the objects arena's sweep vector, which a stream of expansions grows too,
/// to a high-water.
///
/// **When it is charged**: once when the namespace is made, and again
/// whenever one of the counted tables reallocates, which is the only time
/// their size changes — each mutation that can grow a table reports whether
/// it did, and only then is the namespace asked what it holds. The names are
/// counted from where the last count stopped (slots are append-only), so a
/// namespace's charge trails its names by at most the slots defined since a
/// table last grew. A spelling's buffers are counted as a running sum,
/// `entries`, which their writers — `insert_scoped`, `index_scoped` and
/// `define_introduced_global` — add to when one of them reallocates, so no
/// recharge walks the spellings. A collection that drops introduced
/// definitions counts the buffers again and gives back what went
/// (`release_introduced`, [`NamespaceCharge::let_go`], 5c.9 on #1055), and
/// `Drop` gives the sum back with the rest. Growth after a namespace is made is charged like the
/// rest: the global environment growing under `eval`, a library's under its
/// body.
///
/// **Borrow-free**: the charge goes through an [`ExternalBytes`] handle,
/// which shares the trigger's count with the heap, because a table grows
/// wherever a definition lands, some under a heap borrow; and the charge is
/// given back through the same handle, because that happens under the
/// heap's mutable borrow too: at classification, when queued host payload
/// entries hold every `Rc` of the namespace (ruling 6 (iv) on #782, #992),
/// or at its drop, in the drain, at the VM's code release, or wherever a
/// host's or a frame's last `Rc` goes, whichever comes first
/// ([`NamespaceCharge::give_up`]). Each namespace is charged once however many specifiers name it:
/// `interaction-environment` and `load` wrap the one global environment.
///
/// **Counted** (#834): `new` counts the namespace in `Heap::namespaces`, and
/// the give-up takes it off again with its `records` and `cells`, through the same
/// handle and for the same reason.
///
/// **What it counts** (#834): `records`, every binding record the namespace
/// holds — one per slot, per scoped entry (the splicing `let-syntax`
/// keywords filed at top level among them), and per read-through record
/// of a host namespace's,
/// which is in no slot until a define or an import adopts it (#835); and
/// `cells`, the cells of its own its records name now. Its weak entries
/// (#836) are not among them: its placeholder store counts a placeholder and
/// its cell, and a host namespace's weak read-through record, in the heap's
/// sums itself, and charges its own buffer and names, until an entry is
/// dropped or adopted into a slot, where this charge counts it from then.
/// The slots stay append-only either way (D1).
/// Each is a running sum, raised as a record or a cell is made
/// (`Environment::count`), `cells` lowered as a record is re-pointed away
/// from an own cell (`Environment::count_cell_let_go`), and both given back
/// to the heap's sums when the namespace drops. Not counted: a frame's
/// imports, a free cell (the one a host namespace's read-through records
/// name among them), and a cell only an importer's record or an export
/// keeps once this namespace re-pointed away from it. `Environment::recount`
/// checks the sums against the tables in the tests.
#[derive(Debug)]
struct NamespaceCharge {
    /// The heap's external-bytes account.
    account: ExternalBytes,
    /// What this namespace has charged and not given back.
    charged: Cell<usize>,
    /// How many slots' names are in `charged`, and their bytes.
    names: Cell<(usize, usize)>,
    /// What the spellings' own buffers hold at their capacities: each
    /// spelling's spilled list of scoped bindings, its index, and its
    /// introduced globals' identities and index. A running sum, kept by the
    /// buffers' writers ([`Environment::charge_entries`]).
    entries: Cell<usize>,
    /// The binding records this namespace holds, as the heap's running sum
    /// counts them (`Heap::binding_records`, #834): given back when it drops.
    records: Cell<usize>,
    /// The cells of its own its records name now, as the heap's running sum
    /// counts them (`Heap::cells`, #834): given back when it drops.
    cells: Cell<usize>,
}

/// `NamespaceCharge::charged` once the charge was given up
/// ([`NamespaceCharge::give_up`]): a count no namespace can reach, so the
/// marker costs no field (a flag would grow the charge, and with it every
/// frame's `RareTables`, which `frame_bytes` charges).
const GIVEN_UP: usize = usize::MAX;

impl NamespaceCharge {
    /// A namespace's charge, which counts it among the heap's namespaces
    /// (`Heap::namespaces`) until it drops.
    fn new(account: ExternalBytes) -> Self {
        account.namespace_made();
        Self {
            account,
            charged: Cell::new(0),
            names: Cell::new((0, 0)),
            entries: Cell::new(0),
            records: Cell::new(0),
            cells: Cell::new(0),
        }
    }

    /// The namespace made `records` binding records and `cells` cells of
    /// its own: added to its sums and the heap's, borrow-free.
    fn count(&self, records: usize, cells: usize) {
        debug_assert!(
            !self.given_up(),
            "a namespace whose charge was given up grew (#992)"
        );
        // In a release build too: a write after the give-up would overwrite
        // the marker and give the charge back a second time at the drop.
        if self.given_up() {
            return;
        }
        if records > 0 {
            self.records.set(self.records.get() + records);
            self.account.records_made(records);
        }
        if cells > 0 {
            self.cells.set(self.cells.get() + cells);
            self.account.cells_made(cells);
        }
    }

    /// One of the namespace's records was re-pointed away from an own cell.
    fn let_go_cell(&self) {
        self.let_go(0, 1);
    }

    /// The namespace let go of `records` binding records and `cells` cells
    /// of its own: the definitions a collection dropped (5c.9, #1055), or an
    /// own cell a record was re-pointed away from.
    fn let_go(&self, records: usize, cells: usize) {
        debug_assert!(
            !self.given_up(),
            "a namespace whose charge was given up grew (#992)"
        );
        // In a release build too: a write after the give-up would overwrite
        // the marker and give the charge back a second time at the drop.
        if self.given_up() {
            return;
        }
        debug_assert!(
            self.cells.get() >= cells && self.records.get() >= records,
            "more records or own cells let go than are counted"
        );
        self.records.set(self.records.get().saturating_sub(records));
        self.cells.set(self.cells.get().saturating_sub(cells));
        self.account.records_let_go(records);
        self.account.cells_let_go(cells);
    }

    /// One spelling's buffers went from `before` bytes to `after`: move the
    /// running sum by the difference, and report whether there was any. A
    /// writer's grow; the pass that drops definitions shrinks them.
    fn resize_entries(&self, before: usize, after: usize) -> bool {
        self.entries.set(self.entries.get() + after - before);
        after != before
    }

    /// The bytes of the names of `slots`, counting only the ones not counted
    /// before.
    fn name_bytes(&self, slots: &[(Rc<str>, TaggedValue)]) -> usize {
        let (counted, bytes) = self.names.get();
        let bytes = bytes
            + slots[counted.min(slots.len())..]
                .iter()
                .map(|(name, _)| RC_COUNTS + name.len())
                .sum::<usize>();
        self.names.set((slots.len(), bytes));
        bytes
    }

    /// Charge the difference between what the namespace holds now, `bytes`,
    /// and what it charged before.
    fn settle(&self, bytes: usize) {
        debug_assert!(
            !self.given_up(),
            "a namespace whose charge was given up grew (#992)"
        );
        // In a release build too: a write after the give-up would overwrite
        // the marker and give the charge back a second time at the drop.
        if self.given_up() {
            return;
        }
        let charged = self.charged.replace(bytes);
        if bytes > charged {
            self.account.charge(bytes - charged);
        } else {
            self.account.release(charged - bytes);
        }
    }
}

impl NamespaceCharge {
    /// Whether the charge was given up ([`NamespaceCharge::give_up`]).
    fn given_up(&self) -> bool {
        self.charged.get() == GIVEN_UP
    }

    /// Give the whole charge back — the bytes, and the namespace with its
    /// records and cells from the heap's sums — once, borrow-free: at
    /// classification when queued host payload entries hold every `Rc` of
    /// the namespace (ruling 6 (iv) on #782, #992), or at its drop,
    /// whichever comes first. The second call does nothing, so the drain and
    /// the VM's code release can drop the last `Rc` in either order.
    ///
    /// Classification gives up only a namespace nothing live reaches: its
    /// holders' owners are unmarked and stay so, since a queued entry is
    /// never traced again, and nothing reads a queued entry, so nothing
    /// defines into it again. `count`, `let_go_cell` and `settle` assert
    /// that in a debug build, and in any build do nothing once
    /// the charge is given up, so that a breach could not give it back
    /// twice. That rests on reachability, not on where the safe points are,
    /// so it takes no `AssertNoGc` (`docs/GC_DESIGN.md` §4.6).
    fn give_up(&self) {
        let charged = self.charged.replace(GIVEN_UP);
        if charged == GIVEN_UP {
            return;
        }
        self.account
            .namespace_dropped(self.records.replace(0), self.cells.replace(0));
        self.account.release(charged);
    }
}

impl Drop for NamespaceCharge {
    fn drop(&mut self) {
        self.give_up();
    }
}

/// The two counts at the head of an `Rc`'s allocation.
pub(crate) const RC_COUNTS: usize = 2 * size_of::<usize>();

/// The stamp's flag that says the frame's [`Environment::frame_bytes`] is in
/// the heap's frame account for the epoch the stamp names (#991): charged at
/// a capture since the last sweep, or counted at the last mark.
pub(crate) const STAMP_CHARGED: u32 = 1;

/// The stamp's flag that says the account also holds
/// [`LEVEL_LINK_BYTES`](crate::cont_value::LEVEL_LINK_BYTES) for the frame: a
/// continuation level it heads (#991, ruling 6 (ii)), taken by a capture this
/// epoch, or reached at the last mark as the level of a continuation marking
/// found live. Set only beside [`STAMP_CHARGED`].
pub(crate) const STAMP_LEVEL: u32 = 2;

/// The stamp's flag that marking sets in place of [`STAMP_LEVEL`] when it
/// re-stamps a level frame at its first visit ([`Environment::count_at_mark`]):
/// the frame was a level in the epoch marking counts in, and its links are
/// counted only if marking also reaches it as the level of a live
/// continuation ([`Environment::count_level_at_mark`]), which turns this
/// flag back into [`STAMP_LEVEL`]. One left when marking ends names links
/// no live continuation holds, and means nothing: a capture's
/// [`Environment::mark_level`] clears it, and the next count reads only
/// [`STAMP_LEVEL`].
pub(crate) const STAMP_WAS_LEVEL: u32 = 4;

/// Where a stamp's epoch starts: above its three flags.
pub(crate) const STAMP_SHIFT: u32 = 3;

/// The bits of a stamp's epoch: what is left of a `u32` beside the flags.
pub(crate) const EPOCH_BITS: u32 = 32 - STAMP_SHIFT;

/// The largest frame epoch; the one after it is 1 (`next_epoch`). 0 is never
/// an epoch, so a stamp of 0 is no capture.
pub(crate) const EPOCH_MAX: u32 = (1 << EPOCH_BITS) - 1;

/// The frame epoch after `epoch`: the next, or 1 after [`EPOCH_MAX`]. The
/// collection that wraps re-stamps or clears every frame its marking reaches
/// ([`Environment::count_at_mark`]), so no reachable stamp names an epoch
/// that comes again.
#[inline]
pub(crate) fn next_epoch(epoch: u32) -> u32 {
    if epoch == EPOCH_MAX { 1 } else { epoch + 1 }
}

/// The bytes of a hash table — `std`'s and `FxHashMap` are `hashbrown`'s —
/// whose `capacity` reports `capacity`: its buckets, each an entry and a
/// control byte, and a group of trailing control bytes. Zero for a table that
/// never allocated.
pub(crate) const fn hash_table_bytes<K, V>(capacity: usize) -> usize {
    if capacity == 0 {
        return 0;
    }
    // `capacity` is the bucket count less an eighth, or less one below 8.
    let buckets = if capacity < 8 {
        capacity + 1
    } else {
        (capacity / 7 * 8).next_power_of_two()
    };
    buckets * (size_of::<(K, V)>() + 1) + 16
}

/// Mint a process-unique, never-reused environment id (0 is reserved: a free
/// cell's owner tag is the fixnum 0, `binding_record.rs`, and a VM link
/// table's `compiled_in` is 0 for code compiled in no namespace, #836).
fn fresh_env_id() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// Environment for variable bindings
///
/// **The raw layer** (#831): the type's name is inside the embedding API's
/// promise, since promised signatures name it, but its methods are not
/// (`docs/README.md`, "Changing the embedding API"). They change without a
/// deprecated twin, and promise only the rules documented on them.
///
/// Uses Rc<RefCell<>> for shared mutable state (needed for set!)
///
/// ## TaggedValue Storage
///
/// Environment internally stores values as `TaggedValue` for memory efficiency:
/// - 8 bytes per binding vs 64+ bytes with `Value`
/// - Faster cloning when closures capture environments
/// - API accepts/returns `Value` for compatibility (converted at boundaries)
///
/// ## Hygiene Support
///
/// Uses Racket-style scope sets hygiene (based on "Binding as Sets of Scopes", Flatt 2016):
///
/// - `bindings`: Simple name → value mapping for top-level bindings (built-ins, global defines)
/// - `scoped_bindings`: name → Vec<ScopedBinding> mapping for hygienic bindings
///   - Each binding has an associated scope set
///   - Lookup finds binding where `binding.scopes ⊆ reference.scopes`
///   - Most specific (largest) matching scope set wins
///
/// Lookup order for `get_with_scopes(name, scopes)`:
/// 1. Collect all bindings where `binding.scopes ⊆ scopes`
/// 2. Return the binding with the largest scope set (most specific)
/// 3. Fall back by name — to simple bindings, and to the name-only view of
///    a scoped definition **only when this resolution did not just reject
///    it**. A binding the rule refused stays refused; the fallback
///    answering it anyway was triage family 36.
///
/// ## The heap a namespace's binding takes (#834)
///
/// Each read or write of a namespace's binding takes `heap: &HeapCell`,
/// the first parameter after the receiver, and borrows it at the
/// **namespace step**: shared where a hit is read, mutable where a binding
/// is written. The borrow covers the binding's record, which is the word in
/// a namespace's slot or scoped entry, and the cell it names
/// (`binding_record.rs`), with a debug check that `heap` is this
/// environment's. A caller that holds the heap across a namespace access
/// panics, in every build.
///
/// A frame's own binding takes no borrow. A frame's import borrows the heap,
/// shared to read it and mutably to write it, since it reads or writes a
/// cell on the heap: the library's, or a declaration's free cell that a
/// declaration view imports through `Cx::import_cell_in_frame`. Installing
/// it takes none. The step is found by the environment's kind where a
/// binding is hit, never by whether it has a parent, and a miss takes no
/// borrow.
///
/// The `_in` cores take the heap already borrowed: `slot_value_in` and
/// `set_slot_value_in` are the step's own bodies, and `define_in` and the
/// test-only `local_value_in` serve the tests in this crate that hold the
/// heap borrowed.
///
/// ## Deliberately not `Clone`
///
/// The binding tables are owned inline, so a derived `Clone` would *fork*
/// them while copying `env_id` — and `env_id` is what a cell's owner tag
/// names (`binding_record.rs`) and what the heap's placeholder list keys a
/// namespace's store on (#836). Two environments sharing an id would each
/// take the other's cells for its own, and a define in one would copy where
/// it should share, or share where it should copy, silently. An environment
/// is shared by its `Rc` and by nothing else; `gc_identity` rests on the same
/// rule. Do not add the derive.
///
/// ## Its trace
///
/// Derived (#686): the value in each of its slots, which in a namespace is
/// the binding's record, and so its cell and value; each cell a frame
/// imports (`frame_imports`); a host namespace's read-through table
/// (`RareTables::read_through`), its `unbound` cell and each read-through
/// record, and through the record the parent's (#835); not its parent. `walks::env` queues an
/// environment in the visitor's walk state, and the collector walks it with
/// the chain it heads, following the parent by reference
/// (`walks::visit_env_chain`), since nearly every environment has one:
/// queueing the parent as well cost a hash lookup and a reference count per environment, about
/// 1% of the tree-walker's chibi suite under stress 1. The sentinel tests
/// `gc_edge_tests::environment_edges` and, for the read-through table,
/// `gc_edge_tests::read_through_edges` put a value behind each edge that
/// nothing else reaches.
#[derive(Debug, Trace)]
pub struct Environment {
    /// The number of the heap its values live on
    /// ([`Heap::id`](crate::heap::Heap::id)): how a heap refuses another's
    /// environment (`Heap::assert_own`), and what a namespace step checks
    /// the heap it borrows against in a debug build. An environment keeps no
    /// handle to its heap (#704); a frame takes its parent's number.
    #[trace(skip, reason = "a number")]
    heap_id: u64,
    /// Simple name-based bindings (for built-ins and top-level)
    /// Stores TaggedValue internally for memory efficiency
    bindings: RefCell<Bindings>,
    /// Process-unique id for this environment, minted at construction and
    /// shared by every holder of its `Rc`. Never reused, unlike an address,
    /// so a cell's owner tag, the placeholder list's key and a VM link
    /// table's `compiled_in` each name one environment for good (#836); see
    /// `gc_identity` for the address-based identity the GC uses to dedup
    /// *live* environments.
    #[trace(skip, reason = "a number minted at construction")]
    env_id: u64,
    /// Scope-aware bindings (for scope sets hygiene)
    /// Each name can have multiple bindings with different scope sets
    scoped_bindings: RefCell<ScopedTable>,
    /// Whether `scoped_bindings` holds a name-visible definition.
    ///
    /// Asked of every frame a name lookup walks past, and the answer is no
    /// for almost every frame — a lambda's parameters are scoped bindings
    /// but not *visible* ones. Kept outside the `RefCell` it describes so
    /// that walking a chain of frames costs a load per frame rather than a
    /// borrow-flag round trip.
    ///
    /// This is the **only** copy of that fact, and it has exactly one
    /// writer — `insert_scoped`. A second copy stored beside the table it
    /// describes is how a lookup comes to miss a binding that scoped
    /// resolution still finds, which is what triage families 36 and 38
    /// were. It latches on and never clears: nothing removes a name-visible
    /// binding from the table, so a `true` is permanent and a stale one would
    /// only cost a borrow, never an answer.
    #[trace(
        skip,
        reason = "a summary of `scoped_bindings`, which is traced in full"
    )]
    has_visible_scoped: Cell<bool>,
    /// Whether a frame's `scoped_bindings` may hold a buffer out of line: a
    /// spelling's list spilled, or a binding's scope set
    /// ([`ScopeSet::heap_bytes`]). False means neither, so
    /// [`Environment::frame_bytes`] skips its walk of the table's entries,
    /// which would sum to nothing (#991): a tree-walker frame binds its
    /// parameters there, one inline entry each, and is sized at every
    /// capture that first charges it.
    ///
    /// Written by [`Environment::insert_scoped_here`] alone, the one writer
    /// of a frame's lists and scope sets: an entry is otherwise only read,
    /// or has its value written (`write_entry`), never its scopes. It
    /// latches on, as a spilled `SmallVec` stays spilled. A namespace's
    /// writer, `insert_scoped_record`, leaves it alone, since only a frame
    /// is sized. `frame_bytes` checks it against the walk in a debug build.
    #[trace(
        skip,
        reason = "a summary of `scoped_bindings`, which is traced in full"
    )]
    scoped_spills: Cell<bool>,
    /// What this environment is ([`Kind`]): a namespace, a frame, or a frame
    /// of the tree-walker's temporaries. Set at construction and never
    /// changed.
    #[trace(skip, reason = "what the environment is, set at construction")]
    kind: Kind,
    /// 1 for a frame of either kind, 0 for a namespace of either kind, set
    /// from `kind` at construction ([`Kind::frame_flag`]).
    /// [`Environment::is_namespace`], asked at each read and write of a
    /// binding, tests it against zero: one load and a `cbz` or `cbnz`, laid
    /// out by LLVM's zero heuristic as `kind == Kind::Namespace` was before
    /// host namespaces, the frame case the fall-through at 39 of its 47
    /// inlined sites. A test of the kind for two namespace values, a range
    /// compare or a single-bit test, gives LLVM no such heuristic: the frame
    /// case was the taken branch at 43 of the 47, and the bit test read +1.25%
    /// tree-walker cycles against main on the aligned GBS (#835).
    #[trace(skip, reason = "a flag set from the kind at construction")]
    frame: u8,
    /// The frame charging stamp (#991, ruling 6 on #782): `epoch <<
    /// STAMP_SHIFT | flags`, 0 when no payload has captured the frame since the epoch it
    /// names. Always 0 in a namespace. Written at capture
    /// ([`Environment::charge_captured`], [`Environment::mark_level`]) and at
    /// the first visit of each collection's marking
    /// ([`Environment::count_at_mark`]). Every nonzero stamp has
    /// [`STAMP_CHARGED`]; [`STAMP_LEVEL`] and [`STAMP_WAS_LEVEL`] only beside
    /// it. It sits in the
    /// padding after the flags above, so the struct is no larger for it
    /// (`environment_size_is_watched`).
    #[trace(skip, reason = "a number")]
    stamp: Cell<u32>,
    /// The tables only a global or a library environment ever fills
    /// ([`RareTables`]), absent until one of them is first written and one
    /// pointer wide either way.
    ///
    /// Out of line because of what this struct's size costs. The tree-walker
    /// builds an environment per call and per `let`-bound temporary, and none
    /// of those ever imports anything or records a macro-introduced global.
    /// Measured 2026-09-19 on four loops, best of five, interleaved with
    /// `main`: adding the link table inline took this struct from 256 bytes
    /// to 264 and that backend 3–4% slower on every program, imports or no;
    /// moving both tables here took it to 224 and 4–6% *faster* than `main`.
    /// It is 184 since #837's second PR took out the macro-expansion
    /// alias table and its latch. `environment_size_is_watched` holds the
    /// line.
    rare: RareCell,
    #[trace(
        skip,
        reason = "the parent, which the collector walks with the chain it heads, following it by reference (`walks::visit_env_chain`)"
    )]
    parent: Option<Rc<Environment>>,
}

/// What an environment is, set by its constructor and never changed (4b's
/// start decision 4 on #782): one type serves namespaces and frames, and the
/// kind says which.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A parentless namespace: the global environment, a library's or a
    /// specifier's, each made without a parent and on a heap
    /// ([`Environment::with_heap`]). It charges the heap's account for its
    /// tables ([`NamespaceCharge`]), indexes a spelling's scoped bindings
    /// past [`INDEX_ABOVE`], and borrows the heap at each read or write of a
    /// binding (the namespace step, #834).
    Namespace,
    /// A host namespace (#835): the namespace `Interpreter::new_environment`
    /// answers, whose parent is the global namespace, a parentless one
    /// ([`Environment::host_namespace`]). Every namespace path is its own:
    /// its definitions and imports are records over cells in its slots
    /// (#834, D1), and it borrows the heap at each read or write of a
    /// binding. It also holds read-through records over its parent's
    /// (`RareTables::read_through`), which are in no slot. It charges its
    /// heap's account for its tables as a parentless namespace does
    /// ([`NamespaceCharge`]), and indexes past [`INDEX_ABOVE`] as one does.
    HostNamespace,
    /// A frame ([`Environment::child_frame`]): a call's or a body's, and the
    /// desugarer's scopes. It never charges, and indexes past
    /// [`FRAME_INDEX_ABOVE`].
    Frame,
    /// A frame the tree-walker made for its CPS code's temporaries, a `let`
    /// temporary's or a continuation's parameter
    /// ([`Environment::for_temporaries`]), where no definition belongs: a
    /// `define` evaluated with it binds in the nearest environment above it
    /// that is not one (#680). Otherwise a frame.
    Temporaries,
}

impl Kind {
    /// [`Environment`]'s `frame` flag for an environment of this kind: 0 for
    /// a namespace of either kind, 1 for a frame of either kind.
    const fn frame_flag(self) -> u8 {
        match self {
            Kind::Namespace | Kind::HostNamespace => 0,
            Kind::Frame | Kind::Temporaries => 1,
        }
    }
}

impl Environment {
    /// Create a new empty namespace whose values live on `heap`: the global
    /// environment, a library's, or one `environment` or an R5RS constructor
    /// builds. It keeps no handle to the heap (#704): whoever reads or
    /// writes its values reaches the heap by another way.
    ///
    /// A namespace charges the heap's external bytes for its tables, now and
    /// as they grow, and gives them back when it drops (`NamespaceCharge`),
    /// so a collection comes as often as the memory namespaces hold calls
    /// for. Borrows `heap` for its account, so it must not be borrowed
    /// mutably here: a test in this crate that holds it passes the account
    /// itself, to `Environment::namespace`.
    ///
    /// Nothing roots the namespace it answers but its caller and, while it
    /// lives, the code compiled in it: the workspace's owners are the machine (the global), the library registry
    /// (a library's) and the heap object of an environment specifier. A host
    /// holds one with `Heap::hold_namespace`, evaluates and defines in it
    /// through that handle (`Backend::eval_in`, `define_in`), and keeps
    /// **that** handle for as long as it uses the namespace: a collection
    /// while no handle holds it frees what is bound there, and holding it
    /// again does not bring that back (#857, #839).
    pub fn with_heap(heap: &SharedHeap) -> Self {
        Self::namespace(&heap.borrow())
    }

    /// [`Environment::with_heap`] with the heap in hand: within the crate,
    /// for the tests that hold it borrowed. It takes the heap's number and
    /// its account ([`Heap::external_bytes_handle`](crate::heap::Heap::external_bytes_handle))
    /// together, so a namespace cannot be charged to another heap's.
    pub(crate) fn namespace(heap: &crate::Heap) -> Self {
        Self::parentless(heap.id(), heap.external_bytes_handle())
    }

    /// A parentless environment of the heap numbered `heap_id`, charging
    /// `account` for its tables.
    fn parentless(heap_id: u64, account: ExternalBytes) -> Self {
        Self::namespace_with(
            heap_id,
            Kind::Namespace,
            Some(NamespaceCharge::new(account)),
            None,
        )
    }

    /// A host namespace over `parent` (#835): what `Heap::new_host_namespace`
    /// makes and holds for `Interpreter::new_environment`. Panics unless
    /// `parent` is a parentless namespace, so no host namespace sits under a
    /// frame or under another host namespace. Its heap is its parent's. Its
    /// `RareTables` is built here under every charging rule, as a parentless
    /// namespace's is: `link_record` needs it.
    pub(crate) fn host_namespace(parent: Rc<Environment>) -> Self {
        assert!(
            parent.kind == Kind::Namespace,
            "a host namespace's parent is a parentless namespace, not a {:?} (#835)",
            parent.kind
        );
        // Charged to its parent's account, its heap's, which every
        // parentless namespace has (#834), as a parentless namespace is
        // charged (the owner's ruling (a) of 2026-11-07 on #835's question
        // 2).
        let charge = Some(NamespaceCharge::new(
            parent
                .rare
                .get()
                .and_then(|rare| rare.namespace.as_ref())
                .expect("a parentless namespace has its charge (#834)")
                .account
                .clone(),
        ));
        Self::namespace_with(parent.heap_id, Kind::HostNamespace, charge, Some(parent))
    }

    /// A namespace of either kind, with its `RareTables` built: the one
    /// struct literal [`Environment::parentless`] and
    /// [`Environment::host_namespace`] share, so the two cannot drift.
    /// Charges what its tables hold from the start when it has a charge.
    fn namespace_with(
        heap_id: u64,
        kind: Kind,
        charge: Option<NamespaceCharge>,
        parent: Option<Rc<Environment>>,
    ) -> Self {
        let env = Environment {
            heap_id,
            bindings: RefCell::new(Bindings::default()),
            env_id: fresh_env_id(),
            scoped_bindings: RefCell::new(ScopedTable::default()),
            has_visible_scoped: Cell::new(false),
            scoped_spills: Cell::new(false),
            kind,
            frame: kind.frame_flag(),
            stamp: Cell::new(0),
            rare: RareCell::new(OnceCell::from(Box::new(RareTables {
                namespace: charge,
                ..RareTables::default()
            }))),
            parent,
        };
        env.recharge();
        env
    }

    /// Create a new environment with a parent: a frame, which never charges
    /// for its tables (`NamespaceCharge`).
    ///
    /// Deprecated for hosts (#831): nothing roots a frame built here between
    /// calls (#620), and `Interpreter::new_environment` answers a host
    /// namespace held (#835). It goes at stage 5e. The workspace builds its
    /// frames with [`Environment::child_frame`]. The VM refuses to evaluate
    /// in a frame built here, with an error naming its kind, where the
    /// tree-walker evaluates in one by name (#835).
    #[deprecated(
        note = "use `Interpreter::new_environment`, which answers an environment held between \
                calls; nothing roots a frame built here (#620), and this goes at stage 5e (#831)"
    )]
    pub fn with_parent(parent: Rc<Environment>) -> Self {
        Self::frame(parent, Kind::Frame)
    }

    /// A frame whose parent is `parent`, which never charges for its tables
    /// (`NamespaceCharge`): the desugarer's scopes, and a frame of the
    /// tree-walker's per call. What [`Environment::with_parent`] made, for
    /// the workspace's own callers once it was deprecated (#831). Hidden,
    /// since a host keeps an environment through `Interpreter::new_environment`,
    /// and raw, as every `Environment` method is.
    #[doc(hidden)]
    pub fn child_frame(parent: Rc<Environment>) -> Self {
        Self::frame(parent, Kind::Frame)
    }

    /// [`Environment::child_frame`] for a frame of the tree-walker's CPS
    /// temporaries, a `let` temporary's or a continuation's parameter, which
    /// is never where a definition binds ([`Environment::holds_temporaries`],
    /// #680). Hidden with it (#831).
    #[doc(hidden)]
    pub fn for_temporaries(parent: Rc<Environment>) -> Self {
        Self::frame(parent, Kind::Temporaries)
    }

    fn frame(parent: Rc<Environment>, kind: Kind) -> Self {
        Environment {
            heap_id: parent.heap_id,
            bindings: RefCell::new(Bindings::default()),
            env_id: fresh_env_id(),
            scoped_bindings: RefCell::new(ScopedTable::default()),
            has_visible_scoped: Cell::new(false),
            scoped_spills: Cell::new(false),
            kind,
            frame: kind.frame_flag(),
            stamp: Cell::new(0),
            rare: RareCell::default(),
            parent: Some(parent),
        }
    }

    /// The number of the heap this environment's values live on
    /// ([`Heap::id`](crate::heap::Heap::id)); a frame's is its parent's.
    #[inline]
    pub fn heap_id(&self) -> u64 {
        self.heap_id
    }

    /// The frame charging stamp (#991): `epoch << STAMP_SHIFT | flags`, or 0. For the
    /// tests; the collector reads it through `count_at_mark`.
    #[cfg(test)]
    pub(crate) fn stamp(&self) -> u32 {
        self.stamp.get()
    }

    /// Whether this frame's bytes are in the frame account for `epoch`.
    #[inline]
    pub(crate) fn charged_in(&self, epoch: u32) -> bool {
        let s = self.stamp.get();
        s >> STAMP_SHIFT == epoch && s & STAMP_CHARGED != 0
    }

    /// Charges this frame and every ancestor not yet charged in `epoch`, at
    /// [`Environment::frame_bytes`] each, and answers the bytes (#991,
    /// ruling 6). Nothing for a namespace, whose tables `NamespaceCharge`
    /// charges, or for a frame charged already this epoch. The caller books
    /// what it answers into the frame account in the same epoch
    /// (`Heap::note_frames`): `alloc_closure`, `alloc_continuation`,
    /// `alloc_environment_specifier` (#1003) and `alloc_macro_with_relinks`
    /// (#1026) do, and a test that calls it bare reads stamps alone.
    ///
    /// Parent-first, so that *a frame stamped this epoch has every ancestor
    /// stamped this epoch, or is under a namespace*, which is why the walk
    /// up may stop at the first ancestor stamped this epoch. At capture
    /// [`Environment::charge_chain`] stamps root first, and nothing else
    /// runs between its stamps: it reaches no heap, only the chain's stamps
    /// and its tables' immutable borrows, so no collection can run inside
    /// it, wherever it is called from. At mark a first visit walks the
    /// chain to a namespace or to an environment already seen
    /// ([`Environment::count_at_mark`]), and no capture runs during
    /// marking. A stale stamp is overwritten, and with it a stale level
    /// flag.
    ///
    /// The check is inline, and the walk out of line: a closure over a frame
    /// charged already, a `let`'s second closure over its call's frame, say,
    /// costs a load and a compare.
    #[inline]
    pub(crate) fn charge_captured(&self, epoch: u32) -> usize {
        if self.is_namespace() || self.charged_in(epoch) {
            return 0;
        }
        self.charge_chain(epoch)
    }

    /// [`Environment::charge_captured`]'s walk, for a frame not charged in
    /// `epoch`. A chain is as deep as the code's lexical nesting, or a
    /// host's frames: a loop (AGENTS.md, "A walk of code grows its stack").
    #[inline(never)]
    fn charge_chain(&self, epoch: u32) -> usize {
        // The unstamped chain, child first.
        let mut chain: SmallVec<[&Environment; 8]> = SmallVec::new();
        chain.push(self);
        let mut next = self.parent.as_deref();
        while let Some(env) = next {
            if env.is_namespace() || env.charged_in(epoch) {
                break;
            }
            chain.push(env);
            next = env.parent.as_deref();
        }
        // The recount's ledger, in a check build (#991, 4f.6b): the
        // namespace's, found by a walk on from the chain's top, a loop.
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        let counts = chain
            .last()
            .expect("the chain holds this frame")
            .frame_counts();
        let mut bytes = 0;
        for env in chain.iter().rev() {
            let frame = env.frame_bytes();
            bytes += frame;
            env.stamp.set(epoch << STAMP_SHIFT | STAMP_CHARGED);
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            counts.ledger_charge(env.env_id, epoch, frame);
        }
        bytes
    }

    /// The account of this frame's namespace: the first namespace up the
    /// parents, found by a loop, since a host's chain may be deep (AGENTS.md,
    /// "A walk of code grows its stack"). Every frame has one: a frame's
    /// chain ends at a namespace, and every namespace has its charge (#834).
    fn frame_counts(&self) -> &ExternalBytes {
        let mut env = self;
        loop {
            if env.is_namespace() {
                return &env
                    .rare
                    .get()
                    .and_then(|rare| rare.namespace.as_ref())
                    .expect("a namespace has its charge (#834)")
                    .account;
            }
            env = env
                .parent
                .as_deref()
                .expect("a frame's chain ends at a namespace");
        }
    }

    /// This frame grew by `bytes` (#991, 4f.6b): charged when it is charged
    /// this epoch, since the account holds it at what it held, through its
    /// namespace's handle ([`ExternalBytes::charge_frame_growth`]), against
    /// the epoch mirrored there; otherwise nothing, its next capture charging
    /// it whole at [`Environment::frame_bytes`]. A frame marking re-stamped is
    /// in the account although its captor died, so its growth counts too.
    ///
    /// Out of line, and cold: only a frame with a stamp gets here, and only
    /// when it grew — a table that reallocated, or a scoped binding whose
    /// scope set or spelling's list holds bytes of its own — and each caller
    /// tests the stamp before it calls, with its own borrows of the frame's
    /// tables ended, so a frame no payload captured pays the test and
    /// nothing else. A frame with a stamp pays the walk to its namespace
    /// before the epoch test, since the epoch is mirrored there: as deep as
    /// the code's lexical nesting, or a host's chain.
    ///
    /// The caller's measurement and this charge must see one epoch, and
    /// they do: nothing between them can collect, since neither this walk
    /// nor the charge reaches a `SharedHeap`, only the parents, their `rare`
    /// tables and the account's cells, and nothing collects without one (so
    /// there is no heap to open an `AssertNoGc` on, AGENTS.md's rule for a
    /// window argued from where the safe points are). A charge that crosses
    /// the threshold raises the pending flag, and the next safe point
    /// collects, as [`ExternalBytes::charge`] does. In a check build it
    /// records the growth in the recount's ledger, which measures the frame
    /// again to check it ([`ExternalBytes::ledger_grow`]).
    #[cold]
    #[inline(never)]
    fn charge_growth(&self, bytes: usize) {
        debug_assert!(!self.is_namespace() && bytes != 0);
        let counts = self.frame_counts();
        if !self.charged_in(counts.frame_epoch()) {
            return;
        }
        counts.charge_frame_growth(bytes);
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        counts.ledger_grow(self.env_id, bytes, self.scoped_spills.get(), || {
            self.frame_bytes()
        });
    }

    /// Records that the account holds this frame's level links for `epoch`
    /// ([`STAMP_LEVEL`]), and answers whether it did not before: the caller
    /// charges [`LEVEL_LINK_BYTES`](crate::cont_value::LEVEL_LINK_BYTES) on
    /// `true`, and on `false` stops, since a walk this epoch took the level
    /// or marking found it one. The frame is charged this epoch already
    /// ([`Environment::charge_captured`] first). A [`STAMP_WAS_LEVEL`] left by
    /// marking names links no live continuation held, and is cleared.
    #[inline]
    pub(crate) fn mark_level(&self, epoch: u32) -> bool {
        debug_assert!(self.charged_in(epoch));
        let s = self.stamp.get();
        self.stamp.set((s | STAMP_LEVEL) & !STAMP_WAS_LEVEL);
        let taken = s & STAMP_LEVEL == 0;
        // The recount's ledger, in a check build (#991, 4f.6b).
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        if taken {
            self.frame_counts()
                .ledger_links(crate::cont_value::LEVEL_LINK_BYTES);
        }
        taken
    }

    /// The count at the first visit of a collection's marking (#991, ruling
    /// 6 (iii)): a frame charged in `epoch`, the collection's, is re-stamped
    /// for `next`, the epoch its sweep starts, and answers its
    /// [`Environment::frame_bytes`], for L. Its level flag becomes
    /// [`STAMP_WAS_LEVEL`]: the links are counted, and the flag kept, only
    /// if marking reaches the frame as the level of a continuation it found
    /// live ([`Environment::count_level_at_mark`]), since a frame can outlive
    /// the capture whose links it headed, through a closure. A stale stamp
    /// is cleared, so that the frame reads as out of the account, and counts
    /// nothing; 0, every namespace's and every frame no payload captured,
    /// counts nothing.
    ///
    /// Every collection, not only the one that wraps: after each marking a
    /// reachable frame's stamp is 0 or names `next`, so at the wrap, where
    /// `next` is 1, no reachable stamp is left to alias a later epoch. A frame
    /// alive but not reached — held by nothing a root reaches, such as a raw
    /// frame of a host — keeps a stale stamp that may alias one; release's
    /// settlement after the sweep books what is counted and not charged as
    /// allocated, so the account still balances, and only pacing moves. It
    /// is the frame account's one exemption. Its stamp misleads growth as it
    /// misleads marking: a define into such a frame is charged its growth
    /// ([`Environment::charge_growth`]) though the account no longer holds
    /// the frame, and a capture of it charges nothing; release's settlement
    /// absorbs both, the surplus reclaimed and the shortfall booked as
    /// allocated. A check build would trip the recount: the ledger's growth
    /// check panics that the ledger does not hold the frame
    /// ([`ExternalBytes::ledger_grow`]), and the settlement's checks fail
    /// (`SharedCounts::check_frame_settlement`). No check build reaches it,
    /// after 2^29 − 1 collections; a test that sets the epoch to alias a
    /// stamp it left on a frame alive and unreached
    /// (`Heap::set_frame_epoch_for_test`) would, and that panic is this
    /// exemption, not an account defect.
    ///
    /// Marking holds `&Heap`; the stamp is a `Cell` on an environment outside
    /// the arenas, and `frame_bytes` borrows the frame's tables immutably
    /// once its trace has let them go. Only a frame with a stamp is sized.
    #[inline]
    pub(crate) fn count_at_mark(&self, epoch: u32, next: u32) -> usize {
        let s = self.stamp.get();
        if s == 0 {
            return 0;
        }
        if s >> STAMP_SHIFT == epoch && s & STAMP_CHARGED != 0 {
            let level = if s & STAMP_LEVEL != 0 {
                STAMP_WAS_LEVEL
            } else {
                0
            };
            self.stamp.set(next << STAMP_SHIFT | STAMP_CHARGED | level);
            self.frame_bytes()
        } else {
            self.stamp.set(0);
            0
        }
    }

    /// The count of a level's links, where marking reaches this frame as the
    /// level of a continuation it found live (#991): a capture's own frame,
    /// or the frame a pending local continuation resumes in, after the frame's
    /// first visit ([`Environment::count_at_mark`]) has re-stamped it for
    /// `next`. A frame that was a level in the epoch marking counts in
    /// ([`STAMP_WAS_LEVEL`]) gets its [`STAMP_LEVEL`] back and answers
    /// [`LEVEL_LINK_BYTES`](crate::cont_value::LEVEL_LINK_BYTES), once; any
    /// other answers 0, its links never charged.
    #[inline]
    pub(crate) fn count_level_at_mark(&self, next: u32) -> usize {
        let s = self.stamp.get();
        if s >> STAMP_SHIFT == next && s & STAMP_WAS_LEVEL != 0 {
            self.stamp.set(s & !STAMP_WAS_LEVEL | STAMP_LEVEL);
            crate::cont_value::LEVEL_LINK_BYTES
        } else {
            0
        }
    }

    /// Sets the stamp, for a test that needs a stale one.
    #[cfg(test)]
    pub(crate) fn set_stamp_for_test(&self, stamp: u32) {
        self.stamp.set(stamp);
    }

    /// Whether this environment has its rare tables, for the tests.
    #[cfg(test)]
    pub(crate) fn has_rare_tables_for_test(&self) -> bool {
        self.rare.get().is_some()
    }

    /// Binds `name` in this frame with nothing charged or recorded for its
    /// growth: for the positive control of the frame account's recount
    /// (#991, 4f.6b), a charge deliberately dropped.
    #[cfg(all(test, any(debug_assertions, feature = "gc-check")))]
    pub(crate) fn bind_uncharged_for_test(&self, name: &str, value: TaggedValue) {
        let _ = self.bindings.borrow_mut().insert(Rc::from(name), value);
    }

    /// Binds `name` in this frame with its growth recorded in the recount's
    /// ledger and not charged to the account: for the positive control of
    /// the never-negative settlement (#991, 4f.6b).
    #[cfg(all(test, any(debug_assertions, feature = "gc-check")))]
    pub(crate) fn bind_unbooked_for_test(&self, name: &str, value: TaggedValue) {
        let before = self.bindings.borrow().heap_bytes();
        let _ = self.bindings.borrow_mut().insert(Rc::from(name), value);
        let after = self.bindings.borrow().heap_bytes();
        if after != before {
            self.frame_counts()
                .ledger_grow(self.env_id, after - before, false, || self.frame_bytes());
        }
    }

    /// Whether this is a frame of the tree-walker's CPS temporaries
    /// ([`Environment::for_temporaries`]), where no definition binds.
    #[inline]
    pub fn holds_temporaries(&self) -> bool {
        self.kind == Kind::Temporaries
    }

    /// What frame this is, for an error that names it: `None` for a
    /// namespace of either kind, which the VM evaluates in, and
    /// `Some("frame")` or `Some("frame of temporaries")` otherwise, which it
    /// refuses (`VmBackend`'s `eval_datum`, #835, and `compile_for_eval`,
    /// which compiles Scheme `eval`'s and `load`'s code and a host
    /// primitive's `Step::Eval`, #853). Hidden, as
    /// [`Environment::child_frame`] and [`Environment::for_temporaries`]
    /// are, and raw, as every `Environment` method is. The predicate the
    /// holder asks, `is_namespace`, stays crate-private (#831's ruling on
    /// question 1; the owner's ruling (a) of 2026-11-07 on #835's question
    /// 5).
    #[doc(hidden)]
    pub fn frame_kind(&self) -> Option<&'static str> {
        match self.kind {
            Kind::Namespace | Kind::HostNamespace => None,
            Kind::Frame => Some("frame"),
            Kind::Temporaries => Some("frame of temporaries"),
        }
    }

    /// Process-unique, never-reused id for this environment's simple
    /// bindings. Always non-zero.
    #[inline(always)]
    pub fn env_id(&self) -> u64 {
        self.env_id
    }

    /// Slot index of `name` in *this* environment's simple bindings
    /// (parents are not consulted). Slot indices are stable for the life
    /// of the environment: redefinition keeps the slot, storing into the
    /// cell its record names in a namespace and overwriting it in a frame.
    #[inline]
    pub fn local_slot(&self, name: &str) -> Option<u32> {
        self.bindings.borrow().slot_of(name)
    }

    /// Read the value in a slot previously obtained from `local_slot`.
    ///
    /// An imported binding is read from the cell it shares with the library
    /// that owns it, so this is the *binding's* current value, never a
    /// snapshot.
    ///
    /// The namespace step's read (#834): a namespace borrows `heap` shared,
    /// and reads the value through the slot's record and its cell; a frame
    /// borrows it only for an import, to read the import's cell.
    #[inline]
    pub fn slot_value(&self, heap: &HeapCell, slot: u32) -> TaggedValue {
        if let Some(step) = self.read_step(heap) {
            return self.slot_value_in(&step, slot);
        }
        self.frame_slot_value(heap, slot)
    }

    /// [`slot_value`](Self::slot_value) for a frame, out of line: nearly
    /// every slot a caller reads is a namespace's.
    #[inline(never)]
    fn frame_slot_value(&self, heap: &HeapCell, slot: u32) -> TaggedValue {
        let tv = self.bindings.borrow().read_slot(slot);
        if tv == TaggedValue::IMPORTED {
            return self.frame_import_value(heap, slot);
        }
        tv
    }

    /// [`slot_value`](Self::slot_value) with the heap already borrowed: the
    /// namespace step's own body (#834). Any environment's slot, a frame's
    /// included. Raw, as every `Environment` method is. The VM reads its
    /// globals through its units' link tables (#836), not by slot.
    #[inline]
    pub fn slot_value_in(&self, heap: &Heap, slot: u32) -> TaggedValue {
        self.check_heap(heap);
        let tv = self.bindings.borrow().read_slot(slot);
        if self.is_namespace() {
            return Record::from_word(tv).value(heap);
        }
        if tv == TaggedValue::IMPORTED {
            return self.frame_import_value_in(heap, slot);
        }
        tv
    }

    /// Overwrite the value in a slot previously obtained from `local_slot`.
    ///
    /// An imported binding is written where it lives, into the cell it
    /// shares with the library: the library sees the assignment, as it does
    /// under chibi and Gauche. R7RS §5.2 calls assigning an imported binding
    /// "an error", so any answer conforms; this is the one that keeps a
    /// location one location.
    ///
    /// The namespace step's write (#834): a namespace borrows `heap`
    /// mutably, and stores into the cell the slot's record names; a frame
    /// borrows it only for an import, to store into the import's cell.
    #[inline]
    pub fn set_slot_value(&self, heap: &HeapCell, slot: u32, value: TaggedValue) {
        if let Some(mut step) = self.write_step(heap) {
            self.set_slot_value_in(&mut step, slot, value);
            return;
        }
        self.frame_set_slot_value(heap, slot, value);
    }

    /// [`set_slot_value`](Self::set_slot_value) for a frame, out of line as
    /// [`frame_slot_value`](Self::frame_slot_value) is. A plain slot is
    /// written with no borrow; an import borrows `heap` mutably before
    /// anything is recorded, and stores into its cell.
    #[inline(never)]
    fn frame_set_slot_value(&self, heap: &HeapCell, slot: u32, value: TaggedValue) {
        let imported = {
            let mut bindings = self.bindings.borrow_mut();
            let imported = bindings.read_slot(slot) == TaggedValue::IMPORTED;
            if !imported {
                crate::census::store(Site::EnvSetSlot, None, value);
                bindings.write_slot(slot, value);
            }
            imported
        };
        if imported {
            let mut step = self.borrow_write(heap);
            let cell = self.frame_import_cell(slot);
            cell.store(&mut step, value, Site::EnvSetSlot);
        }
    }

    /// [`set_slot_value`](Self::set_slot_value) with the heap already
    /// borrowed mutably: the namespace step's body, a store into the cell
    /// the slot's record names. A frame's slot is written as
    /// [`frame_set_slot_value`](Self::frame_set_slot_value) writes it, with
    /// the heap in hand.
    fn set_slot_value_in(&self, heap: &mut Heap, slot: u32, value: TaggedValue) {
        self.check_heap(heap);
        let word = self.bindings.borrow().read_slot(slot);
        if self.is_namespace() {
            let cell = Record::from_word(word).cell(heap);
            cell.store(heap, value, Site::EnvSetSlot);
        } else if word == TaggedValue::IMPORTED {
            let cell = self.frame_import_cell(slot);
            cell.store(heap, value, Site::EnvSetSlot);
        } else {
            crate::census::store(Site::EnvSetSlot, None, value);
            self.bindings.borrow_mut().write_slot(slot, value);
        }
    }

    /// The cell a frame's imported slot names: its entry in
    /// `frame_imports`. An imported slot is written with its entry
    /// (`frame_import`) and a definition over it drops both
    /// (`define_here`), so a marker without a cell is a bug here, not a
    /// state a program can reach.
    fn frame_import_cell(&self, slot: u32) -> BindingCell {
        self.rare
            .get()
            .and_then(|rare| rare.frame_imports.borrow().get(slot as usize).copied())
            .flatten()
            .unwrap_or_else(|| {
                unreachable!("slot {slot} holds the import marker but names no cell")
            })
    }

    /// A frame's import, read with the heap borrowed. Kept out of line:
    /// `slot_value_in` is inlined into its callers, and a frame's import is
    /// rare there, where the environment is nearly always a namespace, a
    /// host's included since #835.
    #[inline(never)]
    fn frame_import_value_in(&self, heap: &Heap, slot: u32) -> TaggedValue {
        self.frame_import_cell(slot).value(heap)
    }

    /// A frame's import, read: it borrows `heap` shared, to read the cell.
    #[inline(never)]
    fn frame_import_value(&self, heap: &HeapCell, slot: u32) -> TaggedValue {
        let cell = self.frame_import_cell(slot);
        cell.value(&self.borrow_read(heap))
    }

    /// Make `slot` of this frame an import of `cell`, or, for `None`, the
    /// frame's own binding again. Allocates nothing on the heap and takes
    /// no borrow of it. A frame charged this epoch is charged its growth
    /// (#991, 4f.6b); the slot's own growth is `define_slot`'s.
    fn set_frame_import(&self, slot: u32, cell: Option<BindingCell>) {
        debug_assert!(!self.is_namespace(), "a namespace's import is a record");
        let slot = slot as usize;
        match cell {
            None => {
                if let Some(rare) = self.rare.get()
                    && let Some(entry) = rare.frame_imports.borrow_mut().get_mut(slot)
                {
                    *entry = None;
                }
            }
            Some(cell) => {
                let (rare, created) = self.rare_or_init();
                let grown = {
                    let mut imports = rare.frame_imports.borrow_mut();
                    let old = imports.capacity();
                    if imports.len() <= slot {
                        imports.resize(slot + 1, None);
                    }
                    imports[slot] = Some(cell);
                    created + (imports.capacity() - old) * size_of::<Option<BindingCell>>()
                };
                // With the borrow ended.
                if grown != 0 && self.stamp.get() != 0 {
                    self.charge_growth(grown);
                }
            }
        }
    }

    /// Bind `name` in this frame as an import of `cell`: the marker in its
    /// slot and the cell in `frame_imports`. No borrow, no allocation.
    fn frame_import(&self, name: Rc<str>, cell: BindingCell) {
        let (slot, _) = self.define_slot(name, TaggedValue::IMPORTED);
        self.set_frame_import(slot, Some(cell));
    }

    /// This namespace made `records` binding records and `cells` cells of
    /// its own (#834): counted on its charge and in the heap's sums. A
    /// frame counts nothing.
    fn count(&self, records: usize, cells: usize) {
        self.count_in(self.rare.get().map(Box::as_ref), records, cells);
    }

    /// [`count`](Self::count) with this environment's `rare` tables in
    /// hand: for an insert arm that has loaded them once already, to ask
    /// whether a placeholder store holds the name (`take_adoptable`).
    #[inline]
    fn count_in(&self, rare: Option<&RareTables>, records: usize, cells: usize) {
        let charge = rare.and_then(|rare| rare.namespace.as_ref());
        debug_assert!(
            charge.is_some() || !self.is_namespace(),
            "a namespace counts its records on its charge"
        );
        if let Some(charge) = charge {
            charge.count(records, cells);
        }
    }

    /// One of this namespace's records was re-pointed away from an own cell
    /// (#834), which an importer's record or an export may still keep.
    fn count_cell_let_go(&self) {
        let charge = self.rare.get().and_then(|rare| rare.namespace.as_ref());
        debug_assert!(
            charge.is_some() || !self.is_namespace(),
            "a namespace counts its cells on its charge"
        );
        if let Some(charge) = charge {
            charge.let_go_cell();
        }
    }

    /// Whether this environment is a namespace of either kind
    /// ([`Kind::Namespace`], [`Kind::HostNamespace`]): records in its slots,
    /// the namespace step, and the namespace-only holder's test
    /// (`Heap::hold_namespace`, #831's ruling on question 1). Either kind
    /// charges for its tables when it has an account ([`NamespaceCharge`])
    /// and indexes at the namespace's threshold ([`Environment::indexes`]).
    /// Asked before a table that frames fill too is measured, so that a frame
    /// skips the measuring for the price of a field read: the kind is in the
    /// struct, where the charge is behind the `rare` box. It tests the
    /// `frame` flag set from the kind, a load and a `cbz` with the frame case
    /// the fall-through (#835).
    #[inline(always)]
    pub(crate) fn is_namespace(&self) -> bool {
        debug_assert_eq!(self.frame, self.kind.frame_flag());
        self.frame == 0
    }

    /// The namespace step's shared borrow (#834): taken where a hit in a
    /// namespace is read, through the record the slot word names. `None` for
    /// a frame, whose own bindings take no borrow.
    #[inline(always)]
    #[must_use = "the step's borrow must span the access"]
    fn read_step<'h>(&self, heap: &'h HeapCell) -> Option<Ref<'h, Heap>> {
        if !self.is_namespace() {
            return None;
        }
        Some(self.borrow_read(heap))
    }

    /// The namespace step's mutable borrow (#834): taken where a namespace's
    /// binding is written, before anything is. `None` for a frame.
    #[inline(always)]
    #[must_use = "the step's borrow must span the access"]
    fn write_step<'h>(&self, heap: &'h HeapCell) -> Option<RefMut<'h, Heap>> {
        if !self.is_namespace() {
            return None;
        }
        Some(self.borrow_write(heap))
    }

    /// The step's shared borrow whatever the kind, with the debug identity
    /// check: for a frame's import, which reads its cell.
    #[inline(always)]
    fn borrow_read<'h>(&self, heap: &'h HeapCell) -> Ref<'h, Heap> {
        let heap = heap.borrow();
        self.check_heap(&heap);
        heap
    }

    /// The step's mutable borrow whatever the kind, with the debug identity
    /// check.
    #[inline(always)]
    fn borrow_write<'h>(&self, heap: &'h HeapCell) -> RefMut<'h, Heap> {
        let heap = heap.borrow_mut();
        self.check_heap(&heap);
        heap
    }

    /// That `heap` is the one this environment's values live on, in a debug
    /// build.
    #[inline(always)]
    fn check_heap(&self, heap: &Heap) {
        debug_assert_eq!(
            heap.id(),
            self.heap_id,
            "a namespace step with another heap's borrow"
        );
    }

    /// After a table reallocated: a namespace charges the heap for what its
    /// tables hold now ([`NamespaceCharge`]). Anything else — a frame —
    /// has nothing to charge here, and finds that out in a load: a frame's
    /// growth goes through [`Environment::charge_growth`] (#991, 4f.6b).
    #[inline]
    fn recharge(&self) {
        if let Some(charge) = self.rare.get().and_then(|rare| rare.namespace.as_ref()) {
            self.settle_charge(charge);
        }
    }

    #[cold]
    #[inline(never)]
    fn settle_charge(&self, charge: &NamespaceCharge) {
        charge.settle(self.table_bytes(charge));
    }

    /// After one spelling's own buffers went from `before` bytes to `after`
    /// (`list_bytes`, `ScopeIndex::buffer_bytes`, `Introduced::buffer_bytes`):
    /// a namespace adds the growth to its running sum
    /// ([`NamespaceCharge`]'s `entries`), and reports whether there was any,
    /// for its caller to recharge. Anything else has no sum, and reports
    /// none.
    fn charge_entries(&self, before: usize, after: usize) -> bool {
        match self.rare.get().and_then(|rare| rare.namespace.as_ref()) {
            Some(charge) => charge.resize_entries(before, after),
            None => false,
        }
    }

    /// What this frame holds, as the frame account charges it (#991, ruling
    /// 6): the frame in its `Rc`'s allocation, its slots' buffer once
    /// spilled, its index, its scoped table with each spelling's list and
    /// each binding's spilled scope set, and its rare tables. Its names are
    /// not counted: a frame's names are the CPS code's shared `Rc<str>`s,
    /// and ruling 6 charges no code. Nor is its parent, which the
    /// parent-first walk charges on its own ([`Environment::charge_captured`]).
    ///
    /// Every field of this struct and of [`RareTables`] is named, so a new
    /// one does not compile here until it says whether it is counted.
    pub(crate) fn frame_bytes(&self) -> usize {
        debug_assert!(!self.is_namespace());
        let Environment {
            // Numbers.
            heap_id: _,
            env_id: _,
            bindings,
            scoped_bindings,
            // Flags and the stamp.
            has_visible_scoped: _,
            scoped_spills,
            kind: _,
            frame: _,
            stamp: _,
            rare,
            // Charged on its own, by the parent-first walk.
            parent: _,
        } = self;
        let mut bytes = RC_COUNTS + size_of::<Environment>() + bindings.borrow().heap_bytes();
        {
            let scoped = scoped_bindings.borrow();
            bytes += hash_table_bytes::<Rc<str>, ScopedBindingList>(scoped.capacity());
            let entries = || {
                scoped
                    .values()
                    .map(|list| {
                        list_bytes(list) + list.iter().map(|b| b.scopes.heap_bytes()).sum::<usize>()
                    })
                    .sum::<usize>()
            };
            if scoped_spills.get() {
                bytes += entries();
            } else {
                debug_assert_eq!(entries(), 0, "a spill `scoped_spills` missed");
            }
        }
        if let Some(rare) = rare.get() {
            let RareTables {
                // A namespace's; empty in a frame.
                introduced_global_names,
                scoped_index,
                frame_imports,
                // A heap value, in the arenas: a namespace's, or a raw
                // frame's that a host asked for (`mutable_specifier`).
                specifier: _,
                // A namespace's; empty in a frame.
                namespace,
                // A namespace's; empty in a frame.
                read_through,
                // A namespace's; empty in a frame.
                placeholders: _,
            } = &**rare;
            debug_assert!(introduced_global_names.borrow().is_empty());
            debug_assert!(read_through.get().is_none());
            debug_assert!(namespace.is_none());
            let scoped_index = scoped_index.borrow();
            bytes += size_of::<RareTables>()
                + hash_table_bytes::<Rc<str>, ScopeIndex>(scoped_index.capacity())
                + scoped_index
                    .values()
                    .map(ScopeIndex::buffer_bytes)
                    .sum::<usize>()
                + frame_imports.borrow().capacity() * size_of::<Option<BindingCell>>();
        }
        bytes
    }

    /// What this namespace's tables hold outside the heap's arenas, as
    /// [`NamespaceCharge`] counts it.
    ///
    /// Every field of this struct and of [`RareTables`] is named, so a new
    /// one does not compile here until it says whether it is counted.
    fn table_bytes(&self, charge: &NamespaceCharge) -> usize {
        let Environment {
            // A number.
            heap_id: _,
            bindings,
            // A number.
            env_id: _,
            scoped_bindings,
            // Flags.
            has_visible_scoped: _,
            scoped_spills: _,
            kind: _,
            frame: _,
            // The frame charging stamp; a namespace's is 0.
            stamp: _,
            rare,
            // An environment of its own, which charges for itself if it is a
            // namespace.
            parent: _,
        } = self;
        // The environment itself, in its `Rc`'s allocation; and each
        // spelling's own buffers, which their writers sum as they grow.
        let mut bytes = RC_COUNTS + size_of::<Environment>() + charge.entries.get();
        {
            let bindings = bindings.borrow();
            let Bindings { slots, index } = &*bindings;
            if slots.spilled() {
                bytes += slots.capacity() * size_of::<(Rc<str>, TaggedValue)>();
            }
            bytes += charge.name_bytes(slots);
            if let Some(index) = index {
                // Its keys are the slots' names, counted above.
                bytes += size_of::<FxHashMap<Rc<str>, u32>>()
                    + hash_table_bytes::<Rc<str>, u32>(index.capacity());
            }
        }
        bytes +=
            hash_table_bytes::<Rc<str>, ScopedBindingList>(scoped_bindings.borrow().capacity());
        if let Some(rare) = rare.get() {
            let RareTables {
                introduced_global_names,
                scoped_index,
                frame_imports,
                // A heap value, in the arenas.
                specifier: _,
                // This account.
                namespace: _,
                read_through,
                // The weak entries' store charges itself, through the same
                // account (#836).
                placeholders: _,
            } = &**rare;
            bytes += size_of::<RareTables>()
                // Its two tables and the renamed globals' names (5c.9); the
                // spellings' buffers are in the sum above.
                + introduced_global_names.borrow().table_bytes()
                + hash_table_bytes::<Rc<str>, ScopeIndex>(scoped_index.borrow().capacity())
                // Always empty in a namespace, whose imports are records.
                + frame_imports.borrow().capacity() * size_of::<Option<BindingCell>>()
                // A host namespace's read-through records (#835): the box and
                // the table's buffer. Its keys are its parent's slot names,
                // shared, and counted there; its records and their cell are
                // objects of the heap, charged in the live bytes.
                + read_through.get().map_or(0, |table| {
                    size_of::<RefCell<ReadThrough>>()
                        + hash_table_bytes::<Rc<str>, Record>(table.borrow().records.capacity())
                });
        }
        bytes
    }

    /// The bytes this namespace has charged the heap's external bytes for
    /// its tables, or `None` for an environment that is not a namespace
    /// (`NamespaceCharge`); 0 once classification gave its charge up (#992).
    pub fn charged_bytes(&self) -> Option<usize> {
        self.rare
            .get()
            .and_then(|rare| rare.namespace.as_ref())
            .map(|charge| {
                if charge.given_up() {
                    0
                } else {
                    charge.charged.get()
                }
            })
    }

    /// Classification's give-up (ruling 6 (iv) on #782, #992): a namespace
    /// gives its charge up ([`NamespaceCharge::give_up`]); anything else
    /// has none. Only for a namespace the queued host payload entries hold
    /// every `Rc` of (`HostPayloadTable::last_holder_namespaces`).
    pub(crate) fn give_up_namespace_charge(&self) {
        if let Some(charge) = self.rare.get().and_then(|rare| rare.namespace.as_ref()) {
            charge.give_up();
        }
    }

    /// This environment's mutable specifier: the same heap object each time
    /// it is asked for, allocated the first time. `interaction-environment`
    /// answers it, so that two calls answer one object as they do under
    /// chibi, Gauche and Chez, and a program that calls it in a loop
    /// allocates nothing; `load` evaluates in it.
    ///
    /// Held in this environment and traced with its bindings, so it lives
    /// while marking reaches the environment. Both backends ask it of the
    /// program's global environment, during a library's load as after it:
    /// the VM answered the library's environment there until its load
    /// stopped swapping the machine's globals (#823). A host may ask it of a
    /// raw frame it holds only by its `Rc`, which no root reaches: the
    /// specifier then dies at the next collection while the frame lives on,
    /// and classification forgets it ([`Environment::forget_specifier`]), so
    /// the next call makes a new one, charging the frame again, and never
    /// answers the dead word.
    pub fn mutable_specifier(self: &Rc<Self>, heap: &HeapCell) -> TaggedValue {
        let (rare, created) = self.rare_or_init();
        // A frame's specifier is legal, over a raw frame
        // (`Cx::alloc_environment_specifier`): a frame charged this epoch is
        // charged the rare tables this made (#991, 4f.6b), and not the
        // specifier's word, which `frame_bytes` does not count.
        if created != 0 && !self.is_namespace() && self.stamp.get() != 0 {
            self.charge_growth(created);
        }
        if let Some(specifier) = rare.specifier.get() {
            return specifier;
        }
        let specifier = heap
            .borrow_mut()
            .alloc_environment_specifier(Rc::clone(self), true);
        rare.specifier.set(Some(specifier));
        specifier
    }

    /// Forget the cached mutable specifier when it is `owner`, the word of
    /// an object classification has found dead
    /// (`HostPayloadTable::queue_dead`): a frame a host holds only by its
    /// `Rc` outlives its specifier, and must not hand out the dead word.
    /// Clears a `Cell` and borrows no heap.
    pub(crate) fn forget_specifier(&self, owner: TaggedValue) {
        if let Some(rare) = self.rare.get()
            && rare
                .specifier
                .get()
                .is_some_and(|specifier| specifier == owner)
        {
            rare.specifier.set(None);
        }
    }

    /// Define a new binding in this environment
    ///
    /// Use this for top-level defines, built-ins, and other simple bindings.
    /// This is the primary API - accepts TaggedValue directly.
    ///
    /// A namespace borrows `heap` mutably on entry, for an insert, a store
    /// or a re-point alike (#834), each a write of the name's record
    /// (`define_record`); a frame takes no borrow.
    pub fn define(&self, heap: &HeapCell, name: impl Into<Rc<str>>, value: TaggedValue) {
        if let Some(mut step) = self.write_step(heap) {
            self.define_record(&mut step, name.into(), value);
            return;
        }
        self.define_here(name.into(), value);
    }

    /// [`define`](Self::define) with the heap already borrowed mutably: a
    /// definition for this crate's tests that hold the heap.
    #[cfg(test)]
    pub(crate) fn define_in(&self, heap: &mut Heap, name: impl Into<Rc<str>>, value: TaggedValue) {
        self.check_heap(heap);
        if self.is_namespace() {
            self.define_record(heap, name.into(), value);
        } else {
            self.define_here(name.into(), value);
        }
    }

    /// `define`'s body for a frame, which takes no step: a frame's own
    /// binding is the word in its slot.
    #[inline]
    fn define_here(&self, name: Rc<str>, value: TaggedValue) {
        debug_assert!(
            !self.is_namespace(),
            "a namespace's definition is a record (`define_record`)"
        );
        crate::census::store(Site::EnvDefine, None, value);
        let (slot, was_imported) = self.define_slot(name, value);
        // A definition is a new binding of this environment's own, whatever
        // the name was before — so an importer that defines a name it
        // imported shadows it here and leaves the library's alone, which is
        // what chibi and Gauche do.
        if was_imported {
            self.set_frame_import(slot, None);
        }
    }

    /// `define` in a namespace, under its mutable step (#834): an insert, a
    /// store or a re-point of `name`'s record.
    ///
    /// - A **store** when the record names a cell of this namespace's own:
    ///   the value goes into it, and the record and the slot stay.
    /// - A **re-point** when it names another's (a definition over an
    ///   import): a fresh cell of this namespace's own, holding `value`, and
    ///   the record names it. The library's cell is left alone, as chibi and
    ///   Gauche leave it, and the slot keeps its record.
    /// - An **insert** for a fresh name: a cell and a record, in a new slot.
    fn define_record(&self, heap: &mut Heap, name: Rc<str>, value: TaggedValue) {
        // A plain binding is reachable by name and by nothing else, so
        // `byname=true` here is a property of the table, not a decision.
        crate::scope_trace::bind(&name, &ScopeSet::new(), true);
        match self.local_slot(&name) {
            Some(slot) => {
                let record = Record::from_word(self.bindings.borrow().read_slot(slot));
                let cell = record.cell(heap);
                if cell.owned_by(heap, self.env_id) {
                    cell.store(heap, value, Site::EnvDefine);
                } else {
                    crate::census::store(Site::EnvDefine, None, value);
                    let fresh = BindingCell::new_own(heap, value, self.env_id);
                    record.repoint(heap, fresh);
                    self.count(0, 1);
                }
            }
            None => {
                // Loaded once, for both tests and the count.
                let rare = self.rare.get().map(Box::as_ref);
                // A definition a macro introduced, which the VM renamed
                // (5c.9): its record is with its identity, in no slot.
                let introduced = rare.and_then(|rare| {
                    let mut introduced = rare.introduced_global_names.borrow_mut();
                    introduced.define(heap, &name, value, self.env_id)
                });
                if let Some(defined) = introduced {
                    let made = usize::from(defined == Defined::Made);
                    self.count_in(rare, made, made);
                    return;
                }
                crate::census::store(Site::EnvDefine, None, value);
                // Both allocations are under one `&mut Heap`, which a
                // collection needs, and allocation never collects
                // (`docs/GC_DESIGN.md` §6): the cell, held only in this
                // local until the record holds it, cannot be swept between.
                let cell = BindingCell::new_own(heap, value, self.env_id);
                match self.take_adoptable(rare, &name) {
                    // A definition of a name a linker asked for (#835,
                    // #836): the read-through record or the placeholder
                    // becomes this namespace's own, in a slot, over the fresh
                    // cell, keeping its word, so code that linked it reads
                    // the cell from now on. A parent's record and cell are
                    // left alone, and a placeholder's own `UNBOUND` cell is
                    // garbage. A strong read-through record was counted when
                    // it was made; a placeholder or a weak one is counted
                    // here, as its store has let go of it.
                    Some((record, adopted)) => {
                        record.adopt(heap, cell);
                        self.append_slot(heap, name, record.word());
                        self.count_in(rare, adopted.records(), 1);
                    }
                    None => {
                        let record = Record::new(heap, cell);
                        self.append_slot(heap, name, record.word());
                        self.count_in(rare, 1, 1);
                    }
                }
            }
        }
    }

    /// A slot for `name`, which has none here, holding `word`: a namespace's
    /// fresh record (#834), or one it adopted (#835, #836). Recharges if a
    /// table grew.
    ///
    /// The one writer of a namespace's slots, so a check build asserts here
    /// that no slot holds a placeholder or a read-through record: a record
    /// in a slot has flags 0 (Rule 1, #836), so every entry the trace skips
    /// is one the sweep's pass may drop, and no slot names a record the pass
    /// dropped. Nothing writes a slot's record's flags or parent after this but
    /// `Heap::adopt_record`, which clears both.
    fn append_slot(&self, heap: &Heap, name: Rc<str>, word: TaggedValue) -> u32 {
        if crate::heap::GC_CHECK && !Record::from_word(word).is_own(heap) {
            flagged_record_in_a_slot(&name);
        }
        let Inserted {
            slot, grew_from, ..
        } = self.bindings.borrow_mut().append(name, word);
        if grew_from.is_some() {
            self.recharge();
        }
        slot
    }

    /// This namespace's record for `name`, or `None` for a frame or a name
    /// with no slot here.
    pub(crate) fn local_record(&self, name: &str) -> Option<Record> {
        if !self.is_namespace() {
            return None;
        }
        let bindings = self.bindings.borrow();
        let slot = bindings.slot_of(name)?;
        Some(Record::from_word(bindings.read_slot(slot)))
    }

    /// The record code compiled in this namespace links for `renamed` where
    /// that is a global the VM renamed a macro's definition to (5c.9, #1055,
    /// `introduced.rs`): its binding, or until its `Define` runs a
    /// placeholder, made at the first link and counted with this namespace's
    /// records. `None` for any other name.
    fn introduced_link(&self, step: &mut Heap, renamed: &str) -> Option<Record> {
        let rare = self.rare.get()?;
        let (record, made) =
            rare.introduced_global_names
                .borrow_mut()
                .link(step, renamed, self.env_id)?;
        if made {
            self.count_in(Some(rare), 1, 1);
        }
        Some(record)
    }

    /// The record of the global `renamed`, which an identity names, once its
    /// `Define` has run: beside its identity (`introduced.rs`), or in a slot
    /// where a program bound the name itself. `None` until then.
    fn introduced_record(&self, step: &Heap, renamed: &str) -> Option<Record> {
        let record = self
            .rare
            .get()
            .and_then(|rare| rare.introduced_global_names.borrow().record_of(renamed));
        match record {
            Some(record) if record.is_placeholder(step) => None,
            Some(record) => Some(record),
            None => self.local_record(renamed),
        }
    }

    /// The placeholder this namespace holds for `name`, for a check build's
    /// test that one a link table names is still held: in its store (#836),
    /// or beside the identity of a definition a macro introduced (5c.9).
    pub(crate) fn held_placeholder(&self, name: &str) -> Option<Record> {
        let stored = self.weak_entries().and_then(|store| store.get(name));
        stored.or_else(|| {
            let rare = self.rare.get()?;
            rare.introduced_global_names.borrow().record_of(name)
        })
    }

    /// The record code compiled in this namespace links for `name` (#835,
    /// #836), made the first time and the same one after:
    /// - its own ([`local_record`](Self::local_record)), in a slot, or beside
    ///   its identity for a definition a macro introduced
    ///   ([`introduced_link`](Self::introduced_link));
    /// - `None` for a frame, and for a name this namespace reaches by a
    ///   visible scoped definition of its own
    ///   ([`read_by_name`](Self::read_by_name)), which [`get`](Self::get)
    ///   finds first and which is read by name;
    /// - in a parentless namespace that does not bind `name`, a placeholder
    ///   (#836): a record of its own with its flag set, over a cell of its
    ///   own holding `TaggedValue::UNBOUND`, kept weakly in its placeholder
    ///   store, never in a slot, until a define or an import adopts it;
    /// - in a host namespace that does not bind `name`, a read-through record
    ///   over its parent's: over the parent's record in a slot, strong, in
    ///   [`ReadThrough`] (a weak one made earlier is promoted there); `None`
    ///   where the parent reaches `name` by a visible scoped definition;
    ///   otherwise over the parent's placeholder, or over the record of a
    ///   definition a macro introduced there (5c.9), weak, in this
    ///   namespace's placeholder store (R7).
    ///
    /// Takes the write step. The reads by name (`get`, `get_with_scopes`,
    /// `Interpreter::lookup_in`, the tree-walker's) never call it, so a read
    /// makes no record. A placeholder and a weak read-through record live
    /// while code that links them is traced, and the sweep's pass drops them
    /// once none is (`placeholder_store.rs`).
    ///
    /// `name` is a [`Spelling`]: a link table hands over each name in the
    /// `Rc` it holds it in, which the store that holds a new placeholder
    /// shares instead of copying the spelling.
    pub(crate) fn link_record<N: Spelling + ?Sized>(
        &self,
        heap: &HeapCell,
        name: &N,
    ) -> Option<Record> {
        let mut step = self.write_step(heap)?;
        let shared = name;
        let name = shared.as_ref();
        if let Some(own) = self.local_record(name) {
            return Some(own);
        }
        if let Some(own) = self.introduced_link(&mut step, name) {
            return Some(own);
        }
        // `get`'s order: a visible scoped definition here comes before the
        // parent and before an unbound name. A record would read another
        // binding than `get` does.
        if self.read_by_name(name) {
            return None;
        }
        if self.kind != Kind::HostNamespace {
            return Some(self.placeholder(&mut step, shared).1);
        }
        let parent = self
            .parent
            .as_deref()
            .expect("a host namespace has its parent");
        // The parent's slot name, shared: this table counts no name of its
        // own.
        let bound = {
            let bindings = parent.bindings.borrow();
            bindings.slot_of(name).map(|slot| {
                let (key, word) = &bindings.slots[slot as usize];
                (Rc::clone(key), Record::from_word(*word))
            })
        };
        match bound {
            Some((key, parent_record)) => Some(self.strong_child(&mut step, key, parent_record)),
            // The parent's own `get` finds a visible scoped definition of
            // its own there: read by name, and no placeholder.
            None if parent.read_by_name(name) => None,
            None => {
                // A definition a macro introduced in the parent is held
                // weakly there, so the child over it is too, or this
                // namespace would keep it: linked code marks the child, and
                // the child its parent (5c.9).
                let (key, record) = match parent.introduced_link(&mut step, name) {
                    Some(record) => (shared.shared(), record),
                    None => parent.placeholder(&mut step, shared),
                };
                Some(self.weak_child(&mut step, key, record))
            }
        }
    }

    /// Whether `get` finds `name` here by the name-only view of a scoped
    /// definition (a visible scoped definition), before any slot's binding
    /// but this namespace's own: the one thing a namespace reaches by name
    /// and not by a slot's record, since #837's second PR deleted the
    /// macro-expansion alias, which was the other.
    ///
    /// [`link_record`](Self::link_record) leaves such a name to be read by
    /// name, which on a VM heap links the heap's by-name record
    /// (`Heap::by_name_record`): a name this namespace defines so, or, for a
    /// host namespace, one its parent does. And `LinkTable::read_cold` and
    /// `LinkTable::assignee` read and write a host namespace's read-through
    /// record by name when the host has gained such a definition since
    /// (#836), a shape `insert_scoped_record` refuses in a debug build
    /// (#835, #836), so that those two tests serve a release build's raw
    /// call alone. On a VM heap only the raw
    /// [`define_scoped_definition`](Self::define_scoped_definition) makes a
    /// visible scoped definition in a namespace; the tree-walker's `Define`
    /// step, the one other maker, links nothing. What becomes of the shape,
    /// and so of the by-name record, is left to #892 (#837's D5). Takes no
    /// borrow of the heap.
    ///
    /// The latch is tested here, as [`get`](Self::get) tests it, before the
    /// lookup it guards: a host namespace's every read of a parent's binding
    /// asks this, and one with no visible scoped definition answers for one
    /// load and no call.
    #[inline]
    pub(crate) fn read_by_name(&self, name: &str) -> bool {
        self.has_visible_scoped.get() && self.visible_scoped_index(name).is_some()
    }

    /// This namespace's weak entries' store, if a linker has made one
    /// (#836).
    #[inline]
    pub(crate) fn weak_entries(&self) -> Option<&PlaceholderStore> {
        self.rare
            .get()?
            .placeholders
            .get()
            .map(PlaceholderHandle::store)
    }

    /// The names this namespace's weak entries' store holds, sorted: its
    /// placeholders (#836), and a host namespace's weak read-through
    /// records. For an integration test of what an expansion leaves in a
    /// namespace (#837). Only with `test-support`.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn weak_entry_names_for_tests(&self) -> Vec<String> {
        let mut names = self
            .weak_entries()
            .map_or_else(Vec::new, PlaceholderStore::names);
        names.sort();
        names
    }

    /// This namespace's weak entries' store, made of `kind` and listed on
    /// `step`'s placeholder list the first time (#836), counting and
    /// charging through this namespace's account.
    fn weak_entries_or_make(&self, step: &Heap, kind: StoreKind) -> &PlaceholderStore {
        let rare = self
            .rare
            .get()
            .expect("a namespace has its tables from construction");
        let store = rare
            .placeholders
            .get_or_init(|| {
                let account = rare
                    .namespace
                    .as_ref()
                    .expect("a namespace has its charge (#834)")
                    .account
                    .clone();
                PlaceholderHandle::new(
                    step.placeholder_list(),
                    PlaceholderStore::new(self.env_id, account, kind),
                )
            })
            .store();
        debug_assert_eq!(
            store.kind(),
            kind,
            "a namespace's weak entries are of one kind"
        );
        store
    }

    /// This parentless namespace's placeholder for `name`, which it does not
    /// bind (#836), with the name its store holds it under: the one in its
    /// store, or a new one, made and held there, counted a record and a cell
    /// in the heap's sums by the store and charged there. A new one is held
    /// under `name`'s own `Rc` where the caller has one ([`Spelling`]): a
    /// unit's every fresh top-level definition links one at load, and its
    /// table already holds the spelling.
    fn placeholder<N: Spelling + ?Sized>(&self, step: &mut Heap, name: &N) -> (Rc<str>, Record) {
        debug_assert_eq!(
            self.kind,
            Kind::Namespace,
            "a host namespace makes no placeholder"
        );
        let store = self.weak_entries_or_make(step, StoreKind::Placeholders);
        if let Some(found) = store.get_key_value(name.as_ref()) {
            return found;
        }
        // Allocation never collects (`docs/GC_DESIGN.md` §6), and both
        // allocations are under the one step: the cell, held in a local,
        // cannot be swept before the record holds it, nor the record before
        // the store does.
        let cell = BindingCell::new_own(step, TaggedValue::UNBOUND, self.env_id);
        let record = Record::placeholder(step, cell);
        let key = name.shared();
        store.insert(Rc::clone(&key), record);
        (key, record)
    }

    /// This host namespace's read-through records, made the first time, and
    /// whether this call made them.
    fn read_through_table<'a>(&'a self, step: &mut Heap) -> (&'a RefCell<ReadThrough>, bool) {
        let rare = self
            .rare
            .get()
            .expect("a host namespace has its tables from construction");
        let made = rare.read_through.get().is_none();
        let table = rare.read_through.get_or_init(|| {
            let unbound = BindingCell::free(step, TaggedValue::UNBOUND);
            Box::new(RefCell::new(ReadThrough {
                unbound,
                records: FxHashMap::default(),
            }))
        });
        (table, made)
    }

    /// This host namespace's read-through record over `parent_record`, its
    /// parent's record for the name in the slot `key` names (#835): the one
    /// in its table, or one made earlier over the parent's placeholder,
    /// which the parent has since adopted, promoted there out of the
    /// placeholder store (#836), or a new one.
    fn strong_child(&self, step: &mut Heap, key: Rc<str>, parent_record: Record) -> Record {
        let (table, made) = self.read_through_table(step);
        let mut table = table.borrow_mut();
        if let Some(&child) = table.records.get(&*key) {
            return child;
        }
        // A weak child (R7) is promoted, so that it is held and dies with
        // this namespace as any child over a bound parent does (SD3): its
        // count moves from the store to this namespace's charge, as the
        // store lets go of it and the count below takes it on. One child a
        // name across the two tables, or a define here would adopt one and
        // leave the other reading the parent.
        let promoted = self.weak_entries().and_then(|store| store.take(&key));
        let child = match promoted {
            Some(child) => {
                debug_assert_eq!(
                    child.parent_record(step),
                    Some(parent_record),
                    "a weak child reads through the placeholder its parent adopted"
                );
                child
            }
            // Allocation never collects (`docs/GC_DESIGN.md` §6), and both
            // allocations are under the one step: the cell is held by the
            // table before the record is made.
            None => Record::read_through(step, table.unbound, parent_record),
        };
        let capacity = table.records.capacity();
        table.records.insert(key, child);
        let grew = made || table.records.capacity() != capacity;
        drop(table);
        self.count(1, 0);
        if grew {
            self.recharge();
        }
        child
    }

    /// This host namespace's weak read-through record over `parents`, its
    /// parent's placeholder for the name `key` (R7, #836), or its record of a
    /// definition a macro introduced there (5c.9): the one in its placeholder
    /// store, or a new one held there, counted a record in the heap's sums by
    /// the store. It names the host's one `unbound` cell, as a strong child
    /// does.
    fn weak_child(&self, step: &mut Heap, key: Rc<str>, parents: Record) -> Record {
        let (table, made) = self.read_through_table(step);
        let unbound = table.borrow().unbound;
        if made {
            self.recharge();
        }
        let store = self.weak_entries_or_make(step, StoreKind::Children);
        if let Some(child) = store.get(&key) {
            debug_assert_eq!(
                child.parent_record(step),
                Some(parents),
                "a weak child reads through the record its parent holds weakly"
            );
            return child;
        }
        let child = Record::read_through(step, unbound, parents);
        store.insert(key, child);
        child
    }

    /// The record a define or an import of `name` here adopts, taken out of
    /// what held it, and where it was counted (#835, #836): a parentless
    /// namespace's placeholder, from its store; a host namespace's strong
    /// read-through record, from [`ReadThrough`], or else its weak one, from
    /// its store. `rare` is this namespace's tables, which its caller loaded.
    ///
    /// The kind test first, as before: a parentless namespace with no store,
    /// as every one is until something links, answers `None` for one load
    /// of the store's cell, with no hash, borrow or `Rc` clone.
    #[inline]
    fn take_adoptable(&self, rare: Option<&RareTables>, name: &str) -> Option<(Record, Adopted)> {
        if self.kind != Kind::HostNamespace {
            let store = rare?.placeholders.get()?;
            return store
                .store()
                .take(name)
                .map(|record| (record, Adopted::FromStore));
        }
        self.take_read_through(rare?, name)
    }

    /// [`take_adoptable`](Self::take_adoptable) in a host namespace: its
    /// strong read-through record for `name`, or else its weak one. At most
    /// one of the two exists (`link_record` promotes a weak one).
    fn take_read_through(&self, rare: &RareTables, name: &str) -> Option<(Record, Adopted)> {
        let strong = rare
            .read_through
            .get()
            .and_then(|table| table.borrow_mut().records.remove(name));
        if let Some(child) = strong {
            return Some((child, Adopted::Counted));
        }
        let store = rare.placeholders.get()?;
        store
            .store()
            .take(name)
            .map(|child| (child, Adopted::FromStore))
    }

    /// Whether a placeholder or a weak read-through record holds `name` here
    /// (#836): `insert_scoped_record` asserts that a host namespace makes
    /// no visible scoped definition over one, which linked code would read
    /// past (and `read_by_name` would then have to send by name).
    fn holds_placeholder(&self, name: &str) -> bool {
        self.weak_entries()
            .is_some_and(|store| store.contains(name))
    }

    /// Make `name` here the binding `cell` is: an import (R7RS §5.2, #406).
    /// What every import in both backends comes to (`Library::import_into`).
    ///
    /// In a namespace, under its mutable step (#834):
    /// - an **insert** when the name has no slot here: a record naming
    ///   `cell`;
    /// - a **re-point** when it has one, a definition or another import:
    ///   the slot keeps its record, which names `cell` from now on;
    /// - a cell of this namespace's own, imported under another name, is
    ///   **copied** by `define`'s rules: two names of one namespace sharing a
    ///   cell would make a later `define` of either assign both.
    ///
    /// In a frame, the marker in its slot and the cell beside it
    /// (`frame_imports`): no borrow of the heap and no allocation.
    ///
    /// See [`BindingCell`] for why every import shares, primitives included.
    pub fn import_cell(&self, heap: &HeapCell, name: impl Into<Rc<str>>, cell: BindingCell) {
        match self.write_step(heap) {
            Some(mut step) => self.bind_cell(&mut step, name.into(), cell),
            None => self.frame_import(name.into(), cell),
        }
    }

    /// [`import_cell`](Self::import_cell) in a namespace, under its step.
    fn bind_cell(&self, heap: &mut Heap, name: Rc<str>, cell: BindingCell) {
        let existing = self.local_record(&name);
        if cell.owned_by(heap, self.env_id) {
            // Two names of one namespace never share a cell, or a later
            // `define` of either would assign both: copied.
            if existing.is_none_or(|record| record.cell(heap) != cell) {
                let value = cell.value(heap);
                self.define_record(heap, name, value);
            }
            return;
        }
        // Every import is traced as a binding by name, a re-point included,
        // as it was when it went through `define_slot`.
        crate::scope_trace::bind(&name, &ScopeSet::new(), true);
        match existing {
            Some(record) => {
                let old = record.cell(heap);
                if old == cell {
                    return;
                }
                if old.owned_by(heap, self.env_id) {
                    self.count_cell_let_go();
                }
                record.repoint(heap, cell);
            }
            None => {
                // Loaded once, for both tests and the count.
                let rare = self.rare.get().map(Box::as_ref);
                // An import of a name the VM gave a macro's definition
                // (5c.9), which a program can write only between bars: the
                // record becomes a slot's, held as any import is, and keeps
                // its word, so that code that linked it reads the import.
                let introduced =
                    rare.and_then(|rare| rare.introduced_global_names.borrow_mut().take(&name));
                if let Some(record) = introduced {
                    if record.is_placeholder(heap) {
                        record.adopt(heap, cell);
                    } else {
                        record.repoint(heap, cell);
                    }
                    self.count_cell_let_go();
                    self.append_slot(heap, name, record.word());
                    return;
                }
                match self.take_adoptable(rare, &name) {
                    // An import of a name a linker asked for (#835, #836):
                    // the read-through record or the placeholder names the
                    // exporter's cell from now on, in a slot, keeping its
                    // word; a placeholder's own `UNBOUND` cell is garbage. A
                    // strong read-through record was counted when it was
                    // made; a placeholder or a weak one is counted here, as
                    // its store has let go of it.
                    Some((record, adopted)) => {
                        record.adopt(heap, cell);
                        self.append_slot(heap, name, record.word());
                        self.count_in(rare, adopted.records(), 0);
                    }
                    None => {
                        let record = Record::new(heap, cell);
                        self.append_slot(heap, name, record.word());
                        self.count_in(rare, 1, 0);
                    }
                }
            }
        }
    }

    /// The cell this environment's own binding of `name` names: a namespace
    /// slot's record's cell; a namespace visible scoped entry's record's
    /// cell, the name-only view [`get`](Self::get) reads; a frame's import's
    /// cell. `None` for a frame's own binding, or a name reached through the
    /// parent.
    ///
    /// What a library exports (`build_library`), and what a test hands
    /// [`import_cell`](Self::import_cell). A namespace borrows `heap`
    /// shared at its step.
    pub fn cell_of(&self, heap: &HeapCell, name: &str) -> Option<BindingCell> {
        if let Some(slot) = self.local_slot(name) {
            let word = self.bindings.borrow().read_slot(slot);
            if let Some(step) = self.read_step(heap) {
                return Some(Record::from_word(word).cell(&step));
            }
            return (word == TaggedValue::IMPORTED).then(|| self.frame_import_cell(slot));
        }
        let i = self.visible_scoped_index(name)?;
        let step = self.read_step(heap)?;
        let table = self.scoped_bindings.borrow();
        let entry = table.get(name)?.get(i)?;
        Some(Record::from_word(entry.tagged_value).cell(&step))
    }

    /// Each name [`local_names`](Self::local_names) lists, with its cell:
    /// the tree-walker's export of a Rust-built library. A namespace; a
    /// frame answers its imports alone.
    pub fn cells(&self, heap: &HeapCell) -> Vec<(String, BindingCell)> {
        let slots = self.named_slots();
        let step = self.read_step(heap);
        let bindings = self.bindings.borrow();
        slots
            .into_iter()
            .filter_map(|(slot, name)| {
                let word = bindings.read_slot(slot);
                let cell = match &step {
                    Some(step) => Record::from_word(word).cell(step),
                    None if word == TaggedValue::IMPORTED => self.frame_import_cell(slot),
                    None => return None,
                };
                Some((name, cell))
            })
            .collect()
    }

    /// Carry `staged_name` from the staging frame `staging` into this
    /// environment as `name`: a staged import arrives as an import of the
    /// same cell (by [`import_cell`](Self::import_cell)'s rules); a staged
    /// own binding as a [`define`](Self::define). `false`, having done
    /// nothing, when `staging` does not bind the name itself.
    ///
    /// For the desugarer's staged import (`desugar_with_imports`): a staging
    /// environment owns nothing, it only carries bindings through, so its
    /// imports arrive as the libraries' cells and not as bindings of an
    /// environment about to be dropped.
    pub fn copy_binding(
        &self,
        heap: &HeapCell,
        name: impl Into<Rc<str>>,
        staging: &Rc<Environment>,
        staged_name: &str,
    ) -> bool {
        debug_assert!(!staging.is_namespace(), "a staging environment is a frame");
        let Some(slot) = staging.local_slot(staged_name) else {
            return false;
        };
        let word = staging.bindings.borrow().read_slot(slot);
        if word == TaggedValue::IMPORTED {
            self.import_cell(heap, name, staging.frame_import_cell(slot));
        } else {
            self.define(heap, name, word);
        }
        true
    }

    /// A frame's `define` without its bookkeeping: writes the slot, and
    /// reports it and whether an import was there before.
    #[inline]
    fn define_slot(&self, name: Rc<str>, value: TaggedValue) -> (u32, bool) {
        // A plain binding is reachable by name and by nothing else, so
        // `byname=true` here is a property of the table, not a decision.
        crate::scope_trace::bind(&name, &ScopeSet::new(), true);
        let Inserted {
            slot,
            was_imported,
            grew_from,
        } = self.bindings.borrow_mut().insert(name, value);
        if let Some(before) = grew_from {
            self.after_growth(before);
        }
        (slot, was_imported)
    }

    /// After a slot's insert reallocated a table that held `before` bytes
    /// ([`Bindings::heap_bytes`]): a namespace recharges ([`NamespaceCharge`]);
    /// a frame with a stamp is charged the growth, if it is charged this
    /// epoch (#991, 4f.6b, [`Environment::charge_growth`]). A frame no
    /// payload captured, as nearly every one is, pays a load.
    #[inline]
    fn after_growth(&self, before: usize) {
        if self.is_namespace() {
            self.recharge();
        } else if self.stamp.get() != 0 {
            let after = self.bindings.borrow().heap_bytes();
            debug_assert!(after >= before, "a frame's slots only grow");
            if after != before {
                self.charge_growth(after - before);
            }
        }
    }

    /// The value of a binding in this environment's own table, read through
    /// its record in a namespace and through its cell for a frame's import.
    /// Every by-name read of the table goes through here; `Bindings` has no
    /// `get` of its own, so none can hand out a record or the marker.
    ///
    /// A hit in a namespace is read at its step, under a shared borrow of
    /// `heap`; a miss takes none, and nor does a frame's own binding (#834).
    /// A frame's import borrows it shared. Both branches stay inline: the
    /// tree-walker's frames are hot.
    #[inline(always)]
    fn local_value(&self, heap: &HeapCell, name: &str) -> Option<TaggedValue> {
        let (slot, tv) = {
            let bindings = self.bindings.borrow();
            let slot = bindings.slot_of(name)?;
            (slot, bindings.read_slot(slot))
        };
        if let Some(step) = self.read_step(heap) {
            return Some(Record::from_word(tv).value(&step));
        }
        if tv == TaggedValue::IMPORTED {
            return Some(self.frame_import_value(heap, slot));
        }
        Some(tv)
    }

    /// [`local_value`](Self::local_value) with the heap already borrowed:
    /// for this crate's tests that hold it.
    #[cfg(test)]
    pub(crate) fn local_value_in(&self, heap: &Heap, name: &str) -> Option<TaggedValue> {
        self.check_heap(heap);
        let (slot, tv) = {
            let bindings = self.bindings.borrow();
            let slot = bindings.slot_of(name)?;
            (slot, bindings.read_slot(slot))
        };
        if self.is_namespace() {
            return Some(Record::from_word(tv).value(heap));
        }
        if tv == TaggedValue::IMPORTED {
            return Some(self.frame_import_value_in(heap, slot));
        }
        Some(tv)
    }

    /// Define a primitive procedure in this environment, through the
    /// namespace view ([`NamespaceView::define_primitive`](crate::NamespaceView::define_primitive)),
    /// which says what it binds.
    ///
    /// The `library` parameter (e.g., `["scheme", "base"]`) is joined with "."
    /// and combined with `name` to produce a `qualified_name` (e.g., `"scheme.base/+"`).
    /// This qualified name is computed once here at init time, avoiding repeated
    /// `format!()` allocations on every primitive call.
    pub fn define_primitive(
        &self,
        heap: &HeapCell,
        name: &'static str,
        arity: crate::procedure::Arity,
        library: Vec<String>,
    ) {
        crate::NamespaceView::of(self).define_primitive(heap, name, arity, library);
    }

    /// Set an existing binding (searches parent environments)
    /// This is the primary API - accepts TaggedValue directly.
    ///
    /// The binding it writes, in a namespace, is written at that
    /// namespace's step, under a mutable borrow of `heap` (#834).
    pub fn set(&self, heap: &HeapCell, name: &str, value: TaggedValue) -> Result<(), String> {
        // A loop up the chain, not a call per parent: a chain is as long as
        // the code is nested, and recursing on it overflowed the native stack
        // (#617).
        let mut env = self;
        loop {
            if let Some(slot) = env.local_slot(name) {
                env.set_slot_value(heap, slot, value);
                return Ok(());
            }
            // The write side of the same fallback `get` takes: a name that
            // reads through to a scoped definition and does not write
            // through to it leaves the two disagreeing.
            if let Some(i) = env.visible_scoped_index(name) {
                let mut step = env.write_step(heap);
                if let Some(bindings) = env.scoped_bindings.borrow_mut().get_mut(name) {
                    write_entry(
                        step.as_deref_mut(),
                        &mut bindings[i],
                        value,
                        Site::EnvSetScoped,
                        true,
                    );
                    return Ok(());
                }
            }
            match &env.parent {
                Some(parent) => env = parent,
                None => return Err(name.to_string()),
            }
        }
    }

    /// Get a TaggedValue from the environment (searches parent environments)
    ///
    /// This is the primary API - returns TaggedValue directly.
    /// For the simple name-based lookup for identifiers.
    ///
    /// A hit in a namespace is read at that namespace's step, under a shared
    /// borrow of `heap`; a miss, and a frame's own binding, take none (#834).
    pub fn get(&self, heap: &HeapCell, name: &str) -> Option<TaggedValue> {
        // Walked iteratively rather than by recursing into the parent: the
        // tree-walker builds a frame per `let`-bound temporary, so this chain
        // is the hottest loop in the backend.
        let mut env = self;
        loop {
            if let Some(tv) = env.local_value(heap, name) {
                return Some(tv);
            }
            // A macro-introduced definition lives under its scopes; this is the
            // name-only view of it. Checked after real bindings, so a binding
            // written in source always wins.
            if env.has_visible_scoped.get()
                && let Some(i) = env.visible_scoped_index(name)
            {
                let step = env.read_step(heap);
                return env.scoped_bindings.borrow()[name]
                    .get(i)
                    .map(|b| resolve(step.as_deref(), b.tagged_value));
            }
            env = env.parent.as_deref()?;
        }
    }

    /// The location `get(name)` reads, or `None` where `get` finds nothing:
    /// [`binding_hit`](Self::binding_hit)'s answer as a place. A hit in a
    /// namespace is located under a shared borrow of `heap`: the cell its
    /// record names, own or imported (#834). A frame's hit takes none: a
    /// frame's import names its cell, and a frame's own binding is its
    /// slot, and neither reads the heap.
    pub fn binding_location(&self, heap: &HeapCell, name: &str) -> Option<BindingLocation> {
        Some(self.binding_hit(name)?.location(self, heap))
    }

    /// Where `get(name)` finds its binding, or `None` where `get` finds
    /// nothing (#837).
    ///
    /// The same walk as [`get`], step for step — a plain binding, then the
    /// name-only view of a scoped definition, then the parent — because the
    /// two must agree on *which* binding the name reaches, or this would
    /// name one and `get` read another. One
    /// shared walk is Track Q's Q7.3; until then they mirror by hand, and
    /// [`binding_location`](Self::binding_location) and `Cx::early_link`
    /// both go through this one.
    ///
    /// Takes no borrow of the heap: a slot's or a scoped entry's word is
    /// its record in a namespace, and a frame's hit is its import's cell or
    /// its own place.
    ///
    /// [`get`]: Self::get
    pub(crate) fn binding_hit(&self, name: &str) -> Option<BindingHit> {
        let mut env = self;
        loop {
            if let Some(slot) = env.local_slot(name) {
                return Some(env.slot_hit(slot));
            }
            if let Some(i) = env.visible_scoped_index(name) {
                let table = env.scoped_bindings.borrow();
                let (spelling, bindings) = table.get_key_value(name)?;
                let word = bindings.get(i)?.tagged_value;
                return Some(if env.is_namespace() {
                    BindingHit::Record(Record::from_word(word))
                } else {
                    BindingHit::Frame(BindingLocation::Scoped(
                        env.env_id(),
                        Rc::clone(spelling),
                        i,
                    ))
                });
            }
            env = env.parent.as_deref()?;
        }
    }

    /// The record an early-bound reference to `name` links when this is
    /// its macro's environment (#837, the owner's ruling E1), and the
    /// location of the record's cell: the record where
    /// [`binding_hit`](Self::binding_hit) finds the name, a namespace's
    /// slot's or scoped entry's, here or in a namespace up the chain. Where
    /// the walk ends at a frame's import, which has no record, a fresh one
    /// over the import's cell, in no slot and counted nowhere, as the
    /// by-name record is not. `None` where the walk finds nothing, or a
    /// frame's own binding, which no early link may name: a frame's place
    /// outlives no form.
    ///
    /// For `Cx::early_link`, which brands the answer: the record is live
    /// only while a root reaches it, and the context's caller pools it
    /// before anything can collect. Borrows `heap` shared to locate the
    /// record's cell, and mutably for the fallback's record.
    pub(crate) fn early_link(
        &self,
        heap: &HeapCell,
        name: &str,
    ) -> Option<(BindingLocation, BindingLink)> {
        match self.binding_hit(name)? {
            BindingHit::Record(record) => {
                let location = record.cell(&self.borrow_read(heap)).location();
                Some((location, BindingLink::new(record)))
            }
            BindingHit::FrameImport(cell) => {
                let record = Record::new(&mut self.borrow_write(heap), cell);
                Some((cell.location(), BindingLink::new(record)))
            }
            BindingHit::Frame(_) => None,
        }
    }

    /// The record a relinked mention of `name` links when this is the
    /// environment its target is asked of (#837's second PR; the owner's
    /// ruling E1, whose text names "the second PR's relink targets"), or
    /// `None` where the target has no record, and the mention is left as
    /// written. Arm by arm, as a record, what the alias relinking installed
    /// until then read:
    ///
    /// - [`RelinkTarget::ByName`]: where [`binding_hit`](Self::binding_hit)
    ///   finds the name. A namespace's slot's or scoped entry's record, its
    ///   own or an import's, here or up the chain; for a frame's import,
    ///   which has no record, a fresh one over the import's cell, as
    ///   [`early_link`](Self::early_link) makes. A frame's own binding has
    ///   no record: a keyword there (a macro or a core-syntax marker) is
    ///   linked by a **snapshot record**, and a variable by nothing, since
    ///   a frame's place outlives no form.
    /// - [`RelinkTarget::Introduced`]: for the VM's renamed global
    ///   ([`IntroducedDefinition::Renamed`]), this namespace's record for
    ///   the global, `None` until its `Define` has run and for a frame;
    ///   for the tree-walker's scoped entry
    ///   ([`IntroducedDefinition::Scoped`]), the record of the entry at
    ///   exactly those scopes in this namespace's own table, never the
    ///   spelling's, and `None` for a frame's.
    /// - [`RelinkTarget::ScopedKeyword`]: the record of the entry at
    ///   exactly those scopes in this environment's own table, for a
    ///   namespace; for a frame (a splice's or a `let-syntax`'s, #424), a
    ///   snapshot record of the keyword the entry holds, and `None` if it
    ///   holds no keyword.
    ///
    /// A snapshot record is a fresh record over a fresh free cell holding
    /// the syntax value read now: in no slot and counted nowhere, as the
    /// fresh record over a frame's import is. A frame's keyword has no
    /// record, and carrying the frame instead is the environment edge
    /// #837's question 4 (a) removes; its binding is made once, by its
    /// `let-syntax` or splice, so the snapshot reads what a read by
    /// identity would. It and the frame import's record allocate at each
    /// ask.
    ///
    /// No answer is a placeholder, a read-through record or the heap's
    /// by-name record ([`Record::refused_as_a_link`]): the walks read
    /// slots and scoped entries, which hold none, and the fresh records
    /// are of the plain kind.
    ///
    /// Ask the real definition environment, never a declarations view of
    /// it: a declaration's cell is a desugar-time location, not the cell
    /// the definition will have.
    ///
    /// For `Cx::relink_link`, which brands the answer: the record is live
    /// only while a root reaches it, and the context's caller pools it
    /// before anything can collect. Borrows `heap` shared to read a
    /// frame's keyword, and mutably for a fresh record.
    pub(crate) fn relink_record(
        &self,
        heap: &HeapCell,
        name: &str,
        target: RelinkTarget<'_>,
    ) -> Option<BindingLink> {
        // The arms that answer a slot's or an entry's record borrow no
        // heap, so nothing else would notice another heap's context here,
        // which would brand the record for a heap it is not on.
        #[cfg(debug_assertions)]
        self.check_heap(&heap.borrow());
        let hit = match target {
            RelinkTarget::ByName => self.binding_hit(name)?,
            RelinkTarget::Introduced(IntroducedDefinition::Renamed(global)) => {
                let step = self.borrow_read(heap);
                return self.introduced_record(&step, global).map(BindingLink::new);
            }
            RelinkTarget::Introduced(IntroducedDefinition::Scoped(scopes)) => {
                return match self.scoped_definition_hit(name, scopes)? {
                    BindingHit::Record(record) => Some(BindingLink::new(record)),
                    // The root of a chain is a namespace; a raw frame root
                    // is not linked.
                    BindingHit::FrameImport(_) | BindingHit::Frame(_) => None,
                };
            }
            RelinkTarget::ScopedKeyword(scopes) => {
                return match self.scoped_definition_hit(name, scopes)? {
                    BindingHit::Record(record) => Some(BindingLink::new(record)),
                    BindingHit::FrameImport(_) => None,
                    BindingHit::Frame(_) => {
                        let value = self.scoped_definition_value(heap, name, scopes)?;
                        self.snapshot_of_syntax(heap, value)
                    }
                };
            }
        };
        match hit {
            BindingHit::Record(record) => Some(BindingLink::new(record)),
            BindingHit::FrameImport(cell) => {
                let record = Record::new(&mut self.borrow_write(heap), cell);
                Some(BindingLink::new(record))
            }
            BindingHit::Frame(_) => {
                // `get` takes `binding_hit`'s walk, so it reads the frame's
                // binding the hit is.
                let value = self.get(heap, name)?;
                self.snapshot_of_syntax(heap, value)
            }
        }
    }

    /// A snapshot record of `value` if it is a keyword's, a macro or a
    /// core-syntax marker: a fresh record over a fresh free cell holding
    /// it ([`relink_record`](Self::relink_record)). `None` for any other
    /// value, a frame's variable's.
    fn snapshot_of_syntax(&self, heap: &HeapCell, value: TaggedValue) -> Option<BindingLink> {
        let mut heap = self.borrow_write(heap);
        if !heap.is_macro(value) && heap.get_core_syntax(value).is_none() {
            return None;
        }
        let cell = BindingCell::free(&mut heap, value);
        Some(BindingLink::new(Record::new(&mut heap, cell)))
    }

    /// Whether `name` is this namespace's import of `location` (#837): a
    /// slot of its own for `name` whose record names a cell this namespace
    /// does not own, at `location`. What `Desugarer::import_of` asks of
    /// each namespace from the use site's up, so that a template's
    /// reference is bound early only where the use site imported the
    /// binding the macro means. `false` for a frame, whose imports hold no
    /// record, for a name with no slot here, for an own binding, and for a
    /// name defined over since its import. Borrows `heap` shared.
    pub(crate) fn imports_location(
        &self,
        heap: &HeapCell,
        name: &str,
        location: &BindingLocation,
    ) -> bool {
        let Some(record) = self.local_record(name) else {
            return false;
        };
        let step = self.borrow_read(heap);
        let cell = record.cell(&step);
        !cell.owned_by(&step, self.env_id) && cell.location() == *location
    }

    /// Where this environment's `slot` lives, as `binding_hit` finds it: a
    /// namespace's record; a frame's import's cell; or a frame's own slot.
    fn slot_hit(&self, slot: u32) -> BindingHit {
        let word = self.bindings.borrow().read_slot(slot);
        if self.is_namespace() {
            return BindingHit::Record(Record::from_word(word));
        }
        if word == TaggedValue::IMPORTED {
            return BindingHit::FrameImport(self.frame_import_cell(slot));
        }
        BindingHit::Frame(BindingLocation::Slot(self.env_id(), slot))
    }

    /// Whether this environment indexes a spelling's scoped bindings when it
    /// has `len` of them: past [`INDEX_ABOVE`] in a namespace of either
    /// kind, a host namespace's included (#835), past [`FRAME_INDEX_ABOVE`]
    /// in a frame of either frame kind ([`Kind`]), which is why a frame of
    /// parameters does not build one per call. The one place the scoped
    /// table's thresholds are applied, so that the writer that builds an
    /// index and the readers that consult it agree on which lists have one.
    /// (The VM's identities, `Introduced`, are recorded only in a namespace,
    /// and carry their own index past [`INDEX_ABOVE`].) The
    /// first test is the one nearly every list fails, so a short list costs a
    /// compare.
    #[inline]
    fn indexes(&self, len: usize) -> bool {
        len > INDEX_ABOVE && (self.is_namespace() || len > FRAME_INDEX_ABOVE)
    }

    /// The index of this environment's scoped bindings of `name`, which the
    /// caller has borrowed and which are `len` long, or `None` for a list
    /// that is not indexed ([`indexes`]) and that a scan answers.
    ///
    /// An indexed list without an index, or with one that does not cover it,
    /// is a broken invariant (`insert_scoped` builds and grows both), and
    /// fails here in a debug build. A release build scans instead, since a
    /// scan answers every question the index does.
    ///
    /// [`indexes`]: Self::indexes
    fn scoped_index(&self, name: &str, len: usize) -> Option<Ref<'_, ScopeIndex>> {
        if !self.indexes(len) {
            return None;
        }
        let index = self.rare.get().and_then(|rare| {
            Ref::filter_map(rare.scoped_index.borrow(), |indexes| indexes.get(name)).ok()
        });
        debug_assert!(
            index.as_ref().is_some_and(|index| index.len() == len),
            "the scoped bindings of `{name}` are {len} long, and their index covers {:?}",
            index.as_ref().map(|index| index.len())
        );
        index.filter(|index| index.len() == len)
    }

    /// Where among `bindings`, this environment's scoped bindings of `name`,
    /// the one at exactly `scopes` is. There is at most one: `insert_scoped`
    /// overwrites a binding at a set already present.
    fn scoped_position(
        &self,
        name: &str,
        bindings: &[ScopedBinding],
        scopes: &ScopeSet,
    ) -> Option<usize> {
        match self.scoped_index(name, bindings.len()) {
            Some(index) => index.exact(scopes).find(|&i| bindings[i].scopes == *scopes),
            None => bindings.iter().position(|b| b.scopes == *scopes),
        }
    }

    /// Visit each of `bindings`, this environment's scoped bindings of
    /// `name`, that can be a candidate for `reference`, newest first, through
    /// the spelling's index when it has one ([`visit_candidates`]).
    fn visit_scoped_candidates(
        &self,
        name: &str,
        bindings: &[ScopedBinding],
        reference: &ScopeSet,
        f: impl FnMut(usize, &ScopedBinding, bool),
    ) {
        let index = self.scoped_index(name, bindings.len());
        visit_candidates(
            bindings,
            |binding| &binding.scopes,
            index.as_deref(),
            reference,
            f,
        );
    }

    /// The location of the scoped definition of `name` whose identity is
    /// exactly `scopes`, in this environment's own table. A namespace reads
    /// it at its step, under a shared borrow of `heap`.
    fn scoped_definition_location(
        &self,
        heap: &HeapCell,
        name: &str,
        scopes: &ScopeSet,
    ) -> Option<BindingLocation> {
        let hit = self.scoped_definition_hit(name, scopes)?;
        Some(hit.location(self, heap))
    }

    /// That definition as [`binding_hit`](Self::binding_hit) answers a
    /// hit: a namespace's entry is a record (#834), a frame's its place.
    /// Takes no borrow of the heap.
    fn scoped_definition_hit(&self, name: &str, scopes: &ScopeSet) -> Option<BindingHit> {
        let table = self.scoped_bindings.borrow();
        let (spelling, bindings) = table.get_key_value(name)?;
        let index = self.scoped_position(name, bindings, scopes)?;
        Some(if self.is_namespace() {
            BindingHit::Record(Record::from_word(bindings[index].tagged_value))
        } else {
            BindingHit::Frame(BindingLocation::Scoped(
                self.env_id(),
                Rc::clone(spelling),
                index,
            ))
        })
    }

    /// What that definition holds — [`scoped_definition_location`]'s read.
    ///
    /// [`scoped_definition_location`]: Self::scoped_definition_location
    fn scoped_definition_value(
        &self,
        heap: &HeapCell,
        name: &str,
        scopes: &ScopeSet,
    ) -> Option<TaggedValue> {
        let step = self.read_step(heap);
        let table = self.scoped_bindings.borrow();
        let bindings = table.get(name)?;
        let position = self.scoped_position(name, bindings, scopes)?;
        Some(resolve(step.as_deref(), bindings[position].tagged_value))
    }

    /// Whether the root of this chain holds *any* top-level definition of
    /// `name` that a macro introduced — the cheap question that lets a caller
    /// skip [`introduced_definition`] for the names it cannot answer, which
    /// is nearly all of them (`list`, `if`, `+`).
    ///
    /// [`introduced_definition`]: Self::introduced_definition
    pub fn has_introduced_definition(&self, name: &str) -> bool {
        // Walked by reference: `root` clones an `Rc` per frame, and this is
        // asked for every name a generated macro mentions.
        let mut root = self;
        while let Some(parent) = root.parent.as_deref() {
            root = parent;
        }
        let renamed = root
            .rare
            .get()
            .is_some_and(|rare| rare.introduced_global_names.borrow().names(name));
        renamed
            || root
                .scoped_bindings
                .borrow()
                .get(name)
                .is_some_and(|bindings| !bindings.is_empty())
    }

    /// The *top-level* definition a macro introduced that `scopes` selects
    /// for `name`, as something a relinked mention can link — or `None` when
    /// `scopes` selects anything else: nothing, a plain binding, or a lexical
    /// one.
    ///
    /// For relinking a generated macro's mention of a definition its own
    /// generator introduced (#408). The bare name does not identify such a
    /// definition: it reaches the latest of that spelling, or a plain
    /// definition that has the name. The mention's scopes do, by the same
    /// rule every scoped reference resolves with.
    ///
    /// Only a definition held by the **root** of this chain qualifies. A
    /// scoped binding in a child frame is a lexical variable — a `let`'s, a
    /// parameter's, an internal define's — which lives in a run-time frame the
    /// use site cannot be given a name for, and which ordinary set-of-scopes
    /// resolution is already the right judge of.
    ///
    /// The two backends store such a definition differently, and the answer
    /// says which: the VM renames it to a global of its own and records the
    /// identity ([`define_introduced_global`]); the tree-walker files it under
    /// its scopes.
    ///
    /// The definition's home is always this chain's root, which every caller
    /// holds already ([`root`](Self::root)), so the answer does not repeat
    /// it. Reads at each namespace's step, under a shared borrow of `heap`
    /// (#834).
    ///
    /// [`define_introduced_global`]: Self::define_introduced_global
    pub fn introduced_definition(
        &self,
        heap: &HeapCell,
        name: &str,
        scopes: &ScopeSet,
    ) -> Option<IntroducedDefinition> {
        let chosen = self.scoped_binding_of(heap, name, scopes).ok()??;
        // Walked by reference: `root` clones an `Rc` per frame.
        let mut root = self;
        while let Some(parent) = root.parent.as_deref() {
            root = parent;
        }
        if let Some(renamed) = root.introduced_global(name, &chosen) {
            return Some(IntroducedDefinition::Renamed(renamed));
        }
        root.scoped_definition_location(heap, name, &chosen)
            .is_some()
            .then_some(IntroducedDefinition::Scoped(chosen))
    }

    /// The global the macro-introduced top-level definition of `name` at
    /// exactly `scopes` was renamed to, if this environment recorded one
    /// ([`define_introduced_global`]). A probe of the spelling's index, so
    /// that nothing has to scan its identities (`introduced.rs`).
    ///
    /// [`define_introduced_global`]: Self::define_introduced_global
    fn introduced_global(&self, name: &str, scopes: &ScopeSet) -> Option<Rc<str>> {
        self.rare
            .get()?
            .introduced_global_names
            .borrow()
            .renamed_to(name, scopes)
            .cloned()
    }

    /// Record that a macro-introduced top-level definition of `name`, at
    /// `scopes`, was renamed to the global `renamed_to`.
    ///
    /// Records the binding identity that later forms resolve at compile and
    /// desugar time, and that definition-environment relinking uses to find
    /// the renamed global. Nothing is bound under the bare name: that would
    /// let a reference from another expansion reach a definition its scopes
    /// reject (#427, triage family 40).
    ///
    /// Two different expansions get different scope sets and so are different
    /// entries, which is the whole point — and which means a program that
    /// expands such a macro `n` times records `n` entries, each with a global
    /// of its own, under the name recorded here. A collection drops the ones
    /// that nothing can reach any more, entry and global together: no code
    /// links the global, and nothing live carries the expansion's scope
    /// (5c.9, #1055, `introduced.rs`).
    ///
    /// Found by the spelling's index rather than scanned for, which is not a
    /// micro-optimisation: a linear scan per insert made compiling `n`
    /// expansions of one spelling quadratic, measured at 12x main for
    /// n = 12000. A repeated identical `(name, scopes)` overwrites, which
    /// happens when one expansion is compiled twice.
    ///
    pub fn define_introduced_global(&self, name: Rc<str>, scopes: ScopeSet, renamed_to: Rc<str>) {
        debug_assert!(self.is_namespace(), "an introduced global is a namespace's");
        let grew = {
            let mut table = self
                .rare
                .get_or_init(Default::default)
                .introduced_global_names
                .borrow_mut();
            // The spelling's identities and index, which a namespace sums.
            let Recorded {
                buffers: (before, after),
                grew: table_grew,
            } = table.record(name, scopes, renamed_to);
            self.charge_entries(before, after) || table_grew
        };
        if grew {
            self.recharge();
        }
    }

    /// Call `f` with each macro-introduced top-level definition of `name`
    /// ([`define_introduced_global`]) that is a candidate for a reference at
    /// `reference`: the scope set it was introduced at, and the global it was
    /// renamed to.
    ///
    /// A callback rather than a returned collection because the caller keeps
    /// only the candidates for one reference, and building a list first meant
    /// cloning every entry — a scope set and an `Rc` apiece — on every scoped
    /// reference to the spelling.
    ///
    /// Through the spelling's index once it has more than eight definitions:
    /// a reference probes one bucket per scope it carries, and is shown only
    /// the definitions filed under them (`scope_index.rs`).
    /// This was a scan, one visit per definition of the spelling for each
    /// reference, and with the same scan of the scoped table it made `n`
    /// expansions of one macro cost time quadratic in `n` (#613).
    ///
    /// Newest first, as `resolve_index` wants each environment's candidates.
    /// No resolution depends on that: each scope set is recorded once, and of
    /// two candidates for one reference [`crate::scope_resolve::resolve_index`]
    /// takes the one that contains the other, or refuses both as ambiguous,
    /// rather than settling them by position. What the order does decide is
    /// how an ambiguity is reported: which binding it names as the pick (the
    /// first of the largest), and so which rivals it lists (those the pick
    /// does not contain), and in what order. Before #613 that followed the
    /// identities map's unspecified order.
    ///
    /// Parents are not walked: a caller that resolves through a chain, as
    /// the VM's alpha-renaming does for a host namespace and the global one
    /// above it (#620, #835), asks each environment of it.
    ///
    /// [`define_introduced_global`]: Self::define_introduced_global
    pub fn for_each_introduced_candidate(
        &self,
        name: &str,
        reference: &ScopeSet,
        f: impl FnMut(&ScopeSet, &Rc<str>),
    ) {
        let Some(rare) = self.rare.get() else {
            return;
        };
        rare.introduced_global_names
            .borrow()
            .for_each_candidate(name, reference, f);
    }

    /// The [`env_id`] of the root of this environment's parent chain — for
    /// asking whether two environments belong to one program or library
    /// without cloning an `Rc` per frame, which [`root`] does.
    ///
    /// [`env_id`]: Self::env_id
    /// [`root`]: Self::root
    pub fn root_id(&self) -> u64 {
        let mut env = self;
        while let Some(parent) = env.parent.as_deref() {
            env = parent;
        }
        env.env_id
    }

    /// The root of this environment's parent chain: for a host form, the
    /// global namespace, past its host namespace
    /// ([`namespace_root`](Self::namespace_root) stops at the host
    /// namespace, #835). Relinking asks it which library holds a
    /// definition a macro introduced. It installed its aliases there until
    /// #837's second PR, which removed them; nothing is installed anywhere
    /// now.
    pub fn root(self: &Rc<Self>) -> Rc<Environment> {
        let mut env = self.clone();
        while let Some(parent) = env.parent.clone() {
            env = parent;
        }
        env
    }

    /// The nearest namespace at or above this environment: itself if it is a
    /// namespace of either kind, else the namespace its frames hang from. For
    /// a host form that is its host namespace; otherwise the parentless root
    /// (the owner's ruling (c) of 2026-11-07 on #835's question 3). Raw, as
    /// [`root`](Self::root) is.
    pub fn namespace_root(self: &Rc<Self>) -> Rc<Environment> {
        let mut env = Rc::clone(self);
        while !env.is_namespace() {
            env = Rc::clone(env.parent.as_ref().expect("a frame has its parent"));
        }
        env
    }

    /// A frame's own binding of `name` (#834): what [`define`](Self::define)
    /// makes in a frame, with no heap, no kind test and no step, for the
    /// tree-walker's per-call binds — a call's parameters and its CPS
    /// temporaries — which are always a frame's. A namespace's binding goes
    /// through `define`, which takes the heap.
    #[inline]
    pub fn bind(&self, name: impl Into<Rc<str>>, value: TaggedValue) {
        debug_assert!(!self.is_namespace(), "`bind` is for a frame's own binding");
        self.define_here(name.into(), value);
    }

    /// [`define_with_scopes`](Self::define_with_scopes) for a frame's own
    /// binding, as [`bind`](Self::bind) is `define`'s.
    #[inline]
    pub fn bind_with_scopes(&self, name: impl Into<Rc<str>>, scopes: ScopeSet, value: TaggedValue) {
        debug_assert!(
            !self.is_namespace(),
            "`bind_with_scopes` is for a frame's own binding"
        );
        let name = name.into();
        if scopes.is_empty() {
            self.define_here(name, value);
        } else {
            self.insert_scoped_here(name, scopes, value, false);
        }
    }

    /// [`define_scoped_definition`](Self::define_scoped_definition) for a
    /// frame's own binding, as [`bind`](Self::bind) is `define`'s.
    #[inline]
    pub fn bind_scoped_definition(
        &self,
        name: impl Into<Rc<str>>,
        scopes: ScopeSet,
        value: TaggedValue,
    ) {
        debug_assert!(
            !self.is_namespace(),
            "`bind_scoped_definition` is for a frame's own binding"
        );
        let name = name.into();
        if scopes.is_empty() {
            self.define_here(name, value);
        } else {
            self.insert_scoped_here(name, scopes, value, true);
        }
    }

    /// Define a binding with a scope set (for scope-based hygiene)
    ///
    /// Use this when creating bindings from binding forms (lambda, let, etc.)
    /// where you want to track the lexical scope for hygiene.
    /// This is the primary API - accepts TaggedValue directly.
    ///
    /// A namespace borrows `heap` mutably on entry (#834); a frame, where
    /// nearly every scoped binding is made, takes no borrow.
    pub fn define_with_scopes(
        &self,
        heap: &HeapCell,
        name: impl Into<Rc<str>>,
        scopes: ScopeSet,
        value: TaggedValue,
    ) {
        use crate::macro_debug;

        let name = name.into();
        if macro_debug::is_enabled() {
            println!(
                "[ENV] Defining '{}' with scopes {} = {:?}",
                name, scopes, value
            );
        }

        self.insert_scoped(heap, name, scopes, value, false);
    }

    /// Store a binding under its scopes, or by name when it has none.
    ///
    /// The one place either kind of scoped binding is written, so the two
    /// public entry points differ only in `visible_by_name` and their docs.
    ///
    /// A scope set already present is *overwritten* rather than pushed
    /// beside. `set_with_scopes` finds a binding by exact scope-set match, so
    /// a second entry for the same set would be unreachable — and every entry
    /// is a GC root (`for_each_gc_edge`), so re-evaluating a top-level
    /// form that expands a macro would otherwise pin one dead value per
    /// evaluation for the life of the process.
    ///
    /// Also the one writer of the spellings' indexes (`RareTables::
    /// scoped_index`): a list that grows past its threshold
    /// ([`Environment::indexes`]) gets one here, and a longer one has each new
    /// position filed in it as it is pushed.
    fn insert_scoped(
        &self,
        heap: &HeapCell,
        name: Rc<str>,
        scopes: ScopeSet,
        value: TaggedValue,
        visible_by_name: bool,
    ) {
        if scopes.is_empty() {
            self.define(heap, name, value);
            return;
        }
        // The step first, before the trace, the latch or the table: a
        // refused borrow then panics with nothing written.
        match self.write_step(heap) {
            Some(mut step) => {
                self.insert_scoped_record(&mut step, name, scopes, value, visible_by_name)
            }
            None => self.insert_scoped_here(name, scopes, value, visible_by_name),
        }
    }

    /// [`insert_scoped`](Self::insert_scoped) in a namespace, under its
    /// mutable step (#834): every scoped entry a namespace holds is a
    /// record over a cell of its own, the tree-walker's introduced
    /// definitions, the splicing `let-syntax` keywords the desugarer files
    /// at top level and a visible definition alike, so that one invariant
    /// covers the table and an overwrite never changes what an entry is.
    ///
    /// A vacant spelling, or a scope set the spelling has no entry at, gets
    /// a fresh record and cell; an entry at exactly `scopes` is stored into,
    /// and keeps its record.
    fn insert_scoped_record(
        &self,
        heap: &mut Heap,
        name: Rc<str>,
        scopes: ScopeSet,
        value: TaggedValue,
        visible_by_name: bool,
    ) {
        crate::scope_trace::bind(&name, &scopes, visible_by_name);
        if visible_by_name {
            // Only the tree-walker makes a visible scoped definition, and it
            // links nothing, so no read-through record, strong or weak, is
            // under one (#835, #836).
            debug_assert!(
                self.kind != Kind::HostNamespace
                    || (self
                        .rare
                        .get()
                        .and_then(|rare| rare.read_through.get())
                        .is_none_or(|table| !table.borrow().records.contains_key(&*name))
                        && !self.holds_placeholder(&name)),
                "a visible scoped definition over a read-through record (#835, #836)"
            );
            self.has_visible_scoped.set(true);
        }
        let env_id = self.env_id;
        // Both allocations are under one `&mut Heap`, which a collection
        // needs, and allocation never collects (`docs/GC_DESIGN.md` §6): the
        // cell, held only in a local until its record holds it, cannot be
        // swept between. Allocating with the scoped table borrowed is
        // sound: the heap is another `RefCell`.
        let fresh = |heap: &mut Heap| {
            let cell = BindingCell::new_own(heap, value, env_id);
            Record::new(heap, cell).word()
        };
        // Reached by its scopes and by no name, so held weakly (5c.9).
        let weak = !visible_by_name;
        if weak {
            heap.note_introduced();
        }
        let (grew, made) = {
            let mut table = self.scoped_bindings.borrow_mut();
            let capacity = table.capacity();
            let (spelling_grew, made) = match table.entry(name) {
                Entry::Vacant(vacant) => {
                    let record = fresh(heap);
                    vacant.insert(smallvec::smallvec![ScopedBinding {
                        scopes,
                        tagged_value: record,
                        visible_by_name,
                        weak,
                    }]);
                    (false, true)
                }
                Entry::Occupied(mut occupied) => {
                    match self.scoped_position(occupied.key(), occupied.get(), &scopes) {
                        Some(position) => {
                            let existing = &mut occupied.get_mut()[position];
                            existing.visible_by_name = visible_by_name;
                            existing.weak = weak;
                            let cell = Record::from_word(existing.tagged_value).cell(heap);
                            cell.store(heap, value, Site::EnvDefine);
                            (false, false)
                        }
                        None => {
                            let before = list_bytes(occupied.get());
                            let record = fresh(heap);
                            occupied.get_mut().push(ScopedBinding {
                                scopes,
                                tagged_value: record,
                                visible_by_name,
                                weak,
                            });
                            let (spelling, bindings) = (occupied.key(), occupied.get());
                            let list_grew = self.charge_entries(before, list_bytes(bindings));
                            let index_grew = self.indexes(bindings.len())
                                && self.index_scoped(spelling, bindings, true).0;
                            (list_grew || index_grew, true)
                        }
                    }
                }
            };
            (table.capacity() != capacity || spelling_grew, made)
        };
        if made {
            self.count(1, 1);
        }
        if grew {
            self.recharge();
        }
    }

    /// [`insert_scoped`](Self::insert_scoped)'s body for a frame, for
    /// non-empty `scopes`: no heap and no step. A namespace's goes through
    /// [`insert_scoped_record`](Self::insert_scoped_record).
    ///
    /// Never inlined, so that its one copy is this crate's, whose instance
    /// of the table's `entry` (the one `insert_scoped_record` uses) inlines
    /// the spelling's hash. Inlined, it was instantiated in the tree-walker,
    /// which binds each call's parameters here, and whether that crate's own
    /// instance of `entry` inlined the hash turned on which codegen unit
    /// rustc put it in: adding the linked variants to `CpsExprKind` moved
    /// it, and the hash out of line cost a tree-walker `fib` 2–3% in cycles
    /// at equal instructions (#837, profiled 2026-11-15). Out of line, it
    /// saved a tree-walker `fib` and a loop 0.6–1.7% of their cycles on the
    /// code before the variants too.
    #[inline(never)]
    fn insert_scoped_here(
        &self,
        name: Rc<str>,
        scopes: ScopeSet,
        value: TaggedValue,
        visible_by_name: bool,
    ) {
        crate::scope_trace::bind(&name, &scopes, visible_by_name);
        if visible_by_name {
            self.has_visible_scoped.set(true);
        }
        let (grew, grown) = {
            let mut table = self.scoped_bindings.borrow_mut();
            // Measured for a namespace, which charges for the table and for
            // each spelling's list, and for a frame with a stamp, which may
            // be charged this epoch and is charged its growth (#991, 4f.6b):
            // the tree-walker binds each call's parameters here, in a fresh
            // frame with no stamp, whose first scoped binding always
            // allocates the table.
            let namespace = self.is_namespace();
            let measured = namespace || self.stamp.get() != 0;
            let capacity = measured.then(|| table.capacity());
            let binding = ScopedBinding {
                scopes,
                tagged_value: value,
                visible_by_name,
                // A frame's binding lives as long as it does.
                weak: false,
            };
            // What a measured frame grew by, beside its table: every term of
            // `frame_bytes` this insert moves. The latch needs none of its
            // own: while it is clear every entry sums to 0, so setting it
            // here adds exactly this binding's bytes and its list's spill,
            // both summed below.
            let mut grown = 0;
            // By entry, so that the frame binding a call's parameters, which
            // finds each spelling vacant, hashes each name once. A vacant
            // spelling's list is inline, in the table's own buffer, which a
            // namespace counts at its capacity already, so it adds nothing
            // to the spellings' sum until it spills.
            let spelling_grew = match table.entry(name) {
                Entry::Vacant(vacant) => {
                    let scope_bytes = binding.scopes.heap_bytes();
                    self.scoped_spills
                        .set(self.scoped_spills.get() | (scope_bytes != 0));
                    if measured {
                        grown += scope_bytes;
                    }
                    vacant.insert(smallvec::smallvec![binding]);
                    false
                }
                Entry::Occupied(mut occupied) => {
                    match self.scoped_position(occupied.key(), occupied.get(), &binding.scopes) {
                        Some(position) => {
                            let existing = &mut occupied.get_mut()[position];
                            existing.tagged_value = binding.tagged_value;
                            existing.visible_by_name = binding.visible_by_name;
                            false
                        }
                        None => {
                            let (before, scope_bytes) = if measured {
                                (list_bytes(occupied.get()), binding.scopes.heap_bytes())
                            } else {
                                (0, 0)
                            };
                            // A second binding of the spelling spills
                            // the list, inline for one.
                            self.scoped_spills.set(true);
                            occupied.get_mut().push(binding);
                            let (spelling, bindings) = (occupied.key(), occupied.get());
                            let after = if measured { list_bytes(bindings) } else { 0 };
                            let list_grew = namespace && self.charge_entries(before, after);
                            if measured && !namespace {
                                debug_assert!(after >= before, "a spelling's list only grows");
                                grown += after - before + scope_bytes;
                            }
                            let index_grew = if self.indexes(bindings.len()) {
                                let (index_grew, index_bytes) =
                                    self.index_scoped(spelling, bindings, measured);
                                grown += index_bytes;
                                index_grew
                            } else {
                                false
                            };
                            list_grew || index_grew
                        }
                    }
                }
            };
            let table_grew = match capacity {
                Some(capacity) if table.capacity() != capacity => {
                    grown += hash_table_bytes::<Rc<str>, ScopedBindingList>(table.capacity())
                        - hash_table_bytes::<Rc<str>, ScopedBindingList>(capacity);
                    true
                }
                _ => false,
            };
            if namespace {
                (table_grew || spelling_grew, 0)
            } else {
                (false, grown)
            }
        };
        if grew {
            self.recharge();
        }
        // With every borrow of the frame's tables ended (#991, 4f.6b).
        if grown != 0 {
            self.charge_growth(grown);
        }
    }

    /// File the binding just pushed onto `bindings`, the scoped bindings of
    /// `name`, in the spelling's index — or build the index, for a list that
    /// has just grown past its threshold. Reports whether a namespace's table
    /// of indexes reallocated, or the spelling's index grew, each of which
    /// it charges for; and for a frame that is `measured`, one with a stamp
    /// (#991, 4f.6b), the bytes its `frame_bytes` grew by here: the rare
    /// tables if this made them, the table of indexes' growth, and the
    /// spelling's index's.
    fn index_scoped(
        &self,
        name: &Rc<str>,
        bindings: &[ScopedBinding],
        measured: bool,
    ) -> (bool, usize) {
        let namespace = self.is_namespace();
        let measured = namespace || measured;
        let (rare, created) = self.rare_or_init();
        let mut indexes = rare.scoped_index.borrow_mut();
        let capacity = measured.then(|| indexes.capacity());
        let (before, after) = match indexes.get_mut(&**name) {
            Some(index) => {
                let before = index.buffer_bytes();
                let newest = bindings.last().expect("a binding was just pushed");
                index.push(&newest.scopes);
                debug_assert_eq!(index.len(), bindings.len());
                (before, index.buffer_bytes())
            }
            None => {
                let sets = bindings.iter().map(|binding| &binding.scopes);
                let index = ScopeIndex::of(sets);
                let after = index.buffer_bytes();
                indexes.insert(Rc::clone(name), index);
                (0, after)
            }
        };
        if namespace {
            let table_grew = capacity.is_some_and(|capacity| indexes.capacity() != capacity);
            let index_grew = self.charge_entries(before, after);
            (table_grew || index_grew, 0)
        } else if let Some(capacity) = capacity {
            debug_assert!(after >= before, "a spelling's index only grows");
            let table = hash_table_bytes::<Rc<str>, ScopeIndex>(indexes.capacity())
                - hash_table_bytes::<Rc<str>, ScopeIndex>(capacity);
            (false, created + table + after - before)
        } else {
            (false, 0)
        }
    }

    /// This environment's rare tables, made now if it had none, and the
    /// bytes made: `size_of::<RareTables>()` if this made them, as
    /// [`Environment::frame_bytes`] counts them, or 0 (#991, 4f.6b).
    fn rare_or_init(&self) -> (&RareTables, usize) {
        let mut created = 0;
        let rare = self.rare.get_or_init(|| {
            created = size_of::<RareTables>();
            Default::default()
        });
        (rare, created)
    }

    /// Define a binding that a name-only lookup can also reach.
    ///
    /// Source-written parameters and internal definitions need this view:
    /// they acquire body scopes while their source references can still be
    /// name-only. All introduced definitions use `define_with_scopes`
    /// instead (#269, #427); their generated getters and setters reach the
    /// scoped binding directly, or, from another library, through the
    /// binding's record (#837).
    ///
    /// The name-only view's reach is plain access — [`get`], [`set`], and
    /// the relinker resolving through them — not scoped resolution's
    /// fallback. A scoped reference whose resolution rejected this binding
    /// stays refused (`get_scoped_fallback` / `set_scoped_fallback`).
    ///
    /// [`get`]: Self::get
    /// [`set`]: Self::set
    ///
    /// It is still **one** binding. An earlier version stored the value under
    /// the bare name as well, and a `set!` through the scoped path then left
    /// the two disagreeing, a value frozen in a copy.
    ///
    /// Borrows `heap` as [`define_with_scopes`](Self::define_with_scopes)
    /// does.
    pub fn define_scoped_definition(
        &self,
        heap: &HeapCell,
        name: impl Into<Rc<str>>,
        scopes: ScopeSet,
        value: TaggedValue,
    ) {
        self.insert_scoped(heap, name.into(), scopes, value, true);
    }

    /// Position of the most recent name-visible scoped definition of `name`
    /// in this environment, if there is one.
    ///
    /// This is the name-only view of a name-visible scoped binding. It is one
    /// cell, not a copy: an earlier version stored the value under the bare
    /// name as well, and a `set!` through the scoped path then left the two
    /// disagreeing, a value frozen in a copy.
    ///
    /// Most recent wins, which is the behaviour from when a definition carried
    /// no scopes at all and each expansion simply overwrote the last.
    ///
    /// Returned as a position rather than a value so the read and the write
    /// share one rule: `get` and `set` must agree on *which* binding the bare
    /// name means, and two predicates that merely look alike would not have to.
    fn visible_scoped_index(&self, name: &str) -> Option<usize> {
        if !self.has_visible_scoped.get() {
            return None;
        }
        let table = self.scoped_bindings.borrow();
        table.get(name)?.iter().rposition(|b| b.visible_by_name)
    }

    /// Assign through a scoped reference, resolving exactly as [`get_with_scopes`]
    /// does: every candidate on the chain, one call to the shared rule, and the
    /// binding it names.
    ///
    /// The two must agree on *which* binding a reference denotes, or a
    /// reference can read one cell and write another. Three ways they did not,
    /// all fixed by resolving here the way the read already did — this used to
    /// walk one environment at a time with an inline copy of the rule:
    ///
    /// - an **ambiguous** reference was settled by scope-set size and written,
    ///   where the read refuses it (#289);
    /// - the walk **stopped at the first frame** holding any candidate, so a
    ///   more specific binding in a parent lost to a less specific one in a
    ///   child (#290);
    /// - the fallback began **at the root**, so a plain binding in between was
    ///   unreachable and a global of the same spelling was written instead
    ///   (#291).
    ///
    /// Nothing is written unless the rule names a binding: an ambiguous
    /// reference leaves every cell as it was, which is what makes the refusal
    /// worth anything.
    ///
    /// The binding it writes, in a namespace, is written at that
    /// namespace's step, under a mutable borrow of `heap` (#834); the
    /// resolution reads scope sets only, and takes none.
    ///
    /// [`get_with_scopes`]: Self::get_with_scopes
    pub fn set_with_scopes(
        &self,
        heap: &HeapCell,
        name: &str,
        scopes: &ScopeSet,
        value: TaggedValue,
    ) -> Result<(), ScopedSetError> {
        if scopes.is_empty() {
            // Empty scopes - use simple lookup
            return self
                .set(heap, name, value)
                .map_err(ScopedSetError::Undefined);
        }

        /// Every candidate binding of `name` on this chain, paired with where
        /// to write it. The read collects values; a write needs the cell, so
        /// this carries the environment and the index instead.
        ///
        /// The order is the read's, and must stay so: latest binding first
        /// within a frame, innermost frame first. That is what
        /// [`crate::scope_resolve::resolve_index`] documents, and the read and
        /// the write have to break a tie the same way or they part company on
        /// exactly the shapes nobody tests.
        fn collect<'a>(
            env: &'a Environment,
            name: &str,
            ref_scopes: &ScopeSet,
            out: &mut Vec<(ScopeSet, (&'a Environment, usize))>,
        ) {
            {
                let scoped = env.scoped_bindings.borrow();
                if let Some(bindings) = scoped.get(name) {
                    env.visit_scoped_candidates(
                        name,
                        bindings,
                        ref_scopes,
                        |index, binding, candidate| {
                            if candidate {
                                out.push((binding.scopes.clone(), (env, index)));
                            }
                        },
                    );
                }
            }
            if let Some(parent) = &env.parent {
                collect(parent, name, ref_scopes, out);
            }
        }

        let mut candidates: Vec<(ScopeSet, (&Environment, usize))> = Vec::new();
        collect(self, name, scopes, &mut candidates);
        let chosen = crate::scope_resolve::resolve_index(name, scopes, &candidates);

        // One record for the whole resolution, as the read writes one. It used
        // to be one per environment, because the walk was per environment —
        // and a trace you cannot compare against the read's is a trace that
        // cannot answer the question it exists for.
        if crate::scope_trace::enabled() {
            use crate::scope_trace::{Op, Outcome};
            let (picked, outcome) = match &chosen {
                Ok(Some(i)) => (Some(candidates[*i].0.clone()), Outcome::Scoped),
                Ok(None) => (None, Outcome::ByName),
                Err(_) => (None, Outcome::Ambiguous),
            };
            crate::scope_trace::resolve(
                name,
                scopes,
                candidates.len(),
                picked.as_ref(),
                Op::Set,
                outcome,
            );
        }

        match chosen {
            Err(ambiguous) => {
                crate::scope_trace::wrote(name, scopes, "ambiguous");
                Err(ScopedSetError::Ambiguous(ambiguous))
            }
            Ok(Some(index)) => {
                let (env, position) = candidates[index].1;
                let mut step = env.write_step(heap);
                let mut scoped = env.scoped_bindings.borrow_mut();
                match scoped.get_mut(name).and_then(|bs| bs.get_mut(position)) {
                    Some(binding) => {
                        write_entry(
                            step.as_deref_mut(),
                            binding,
                            value,
                            Site::EnvSetScoped,
                            false,
                        );
                        drop(scoped);
                        crate::scope_trace::wrote(name, scopes, "scoped");
                        Ok(())
                    }
                    // The table cannot shrink between collecting and writing —
                    // nothing removes a scoped binding — so this is
                    // unreachable rather than merely unlikely. Reported as
                    // undefined instead of panicking because a wrong answer
                    // here is a lost assignment, not a corrupt one.
                    None => Err(ScopedSetError::Undefined(name.to_string())),
                }
            }
            Ok(None) => {
                let landed = self.set_scoped_fallback(heap, name, scopes, value);
                crate::scope_trace::wrote(
                    name,
                    scopes,
                    if landed.is_ok() {
                        "byname"
                    } else {
                        "undefined"
                    },
                );
                landed.map_err(ScopedSetError::Undefined)
            }
        }
    }

    /// The by-name fallback for a scoped assignment no scoped binding
    /// answered — [`get_scoped_fallback`]'s mirror, and deliberately the same
    /// shape: plain binding, then the name-only view of a scoped definition,
    /// then the parent.
    ///
    /// It starts where the resolution started, not at the root. Starting at
    /// the root was #291: a plain binding in an intervening frame could be
    /// read through this reference and not written, and with a global of the
    /// same spelling in scope the assignment left the frame entirely and
    /// changed the global instead.
    ///
    /// The one asymmetry with [`get`] is the same one the read has: a frame's
    /// name-only view is skipped when this resolution *rejected* the binding
    /// behind it. Reaching by spelling a binding set-of-scopes resolution just
    /// refused would override the rule with the capture scope sets exist to
    /// replace, and it must hold on both sides or a reference could clobber by
    /// spelling what it may not read.
    ///
    /// [`get_scoped_fallback`]: Self::get_scoped_fallback
    /// [`get`]: Self::get
    fn set_scoped_fallback(
        &self,
        heap: &HeapCell,
        name: &str,
        scopes: &ScopeSet,
        value: TaggedValue,
    ) -> Result<(), String> {
        // A loop up the chain, as `set` walks it (#617).
        let mut env = self;
        loop {
            if let Some(slot) = env.local_slot(name) {
                env.set_slot_value(heap, slot, value);
                return Ok(());
            }
            if env.has_visible_scoped.get()
                && let Some(i) = env.visible_scoped_index(name)
            {
                let table = env.scoped_bindings.borrow();
                if let Some(binding) = table.get(name).and_then(|bs| bs.get(i)) {
                    // Provably dead on this path, and asserted rather than pruned
                    // for the reason `get_scoped_fallback` gives for its twin: the
                    // fallback runs only after resolution rejected every scoped
                    // binding on this chain, so a candidate showing up here means
                    // the rule changed underneath and family 36 is back.
                    debug_assert!(
                        !crate::scope_resolve::is_candidate(&binding.scopes, scopes),
                        "set_scoped_fallback reached a binding of `{name}` that is a \
                         candidate for {scopes} — resolution should have written it"
                    );
                    if crate::scope_resolve::is_candidate(&binding.scopes, scopes) {
                        drop(table);
                        let mut step = env.write_step(heap);
                        let mut table = env.scoped_bindings.borrow_mut();
                        if let Some(binding) = table.get_mut(name).and_then(|bs| bs.get_mut(i)) {
                            write_entry(
                                step.as_deref_mut(),
                                binding,
                                value,
                                Site::EnvSetScoped,
                                false,
                            );
                            return Ok(());
                        }
                        return Err(name.to_string());
                    }
                }
                // Rejected for these scopes: fall through to the parent rather
                // than clobber it by spelling.
            }
            match &env.parent {
                Some(parent) => env = parent,
                None => return Err(name.to_string()),
            }
        }
    }

    /// Get a value with scope sets (for hygienic lookup)
    ///
    /// This is the key lookup algorithm for scope-based hygiene:
    /// 1. Collect all bindings for this name where `binding.scopes ⊆ reference.scopes`
    /// 2. Return the binding with the largest scope set (most specific match)
    /// 3. Fall back by name via [`get_scoped_fallback`] — which answers from
    ///    plain bindings freely, but never from the name-only
    ///    view of a scoped binding this resolution rejected in step 1. So a
    ///    scoped reference can come back `None` for a name a plain [`get`]
    ///    would answer; that refusal is the fix for triage family 36, and it
    ///    is what chibi answers for the same shapes.
    ///
    /// The "most specific" rule ensures that inner bindings shadow outer ones
    /// when their scopes are a subset of the reference's scopes.
    ///
    /// [`get_scoped_fallback`]: Self::get_scoped_fallback
    /// [`get`]: Self::get
    ///
    /// `Err` when step 2 has no most specific match to return: two candidates
    /// neither of which contains the other. The caller reports it — a
    /// `DesugarError` in the desugarer, an `EvalError` here at runtime — since
    /// no answer would be better than a guess. See [`AmbiguousReference`].
    ///
    /// Each namespace's hit is read at its step, under a shared borrow of
    /// `heap` (#834).
    pub fn get_with_scopes(
        &self,
        heap: &HeapCell,
        name: &str,
        scopes: &ScopeSet,
    ) -> Result<Option<TaggedValue>, Box<AmbiguousReference>> {
        self.resolve_with_scopes(heap, name, scopes)
            .map(|(value, _)| value)
    }

    /// [`get_with_scopes`], also saying **how** the read ended: `true` when a
    /// binding's scopes selected it, `false` when it was answered by the
    /// name — step 3 — or by nothing.
    ///
    /// For a caller that has to know whether a reference is *headed for the
    /// by-name view* without resolving it a second time: the desugarer
    /// resolves every reference once already, to refuse syntax used as a
    /// value, and early binding (#438) asks exactly this of the same
    /// reference.
    ///
    /// Borrows `heap` as [`get_with_scopes`] does.
    ///
    /// [`get_with_scopes`]: Self::get_with_scopes
    pub fn resolve_with_scopes(
        &self,
        heap: &HeapCell,
        name: &str,
        scopes: &ScopeSet,
    ) -> Result<(Option<TaggedValue>, bool), Box<AmbiguousReference>> {
        use crate::macro_debug;

        let debug = macro_debug::is_enabled();

        if debug {
            println!("[ENV] Looking up '{}' with scopes {}", name, scopes);
        }

        if scopes.is_empty() {
            // Empty scopes = simple lookup (top-level identifiers)
            if debug {
                println!("[ENV]   Empty scopes -> simple lookup");
            }
            let result = self.get(heap, name);
            if debug {
                match result {
                    Some(tv) => println!("[ENV]   Result: {tv:?}"),
                    None => println!("[ENV]   Result: NOT FOUND"),
                }
            }
            return Ok((result, false));
        }

        // Every binding of this name in this environment and its parents,
        // in the order `resolve_scoped` wants them.
        let mut candidates: Vec<(ScopeSet, TaggedValue)> = Vec::new();
        self.collect_scoped_candidates(heap, name, scopes, &mut candidates, debug);

        // One rule, shared with the VM's renamer: see
        // `crate::scope_resolve::resolve_scoped`. `None` means no candidate
        // was a subset, and the unmarked binding answers instead.
        // The rule hands back *which* candidate won, so the trace names the
        // binding it actually chose. Searching `candidates` for the winning
        // value instead named whichever came first when two held the same one
        // — and at `phase=desugar` every binder is the same placeholder.
        let chosen = crate::scope_resolve::resolve_index(name, scopes, &candidates);
        // The fallback runs before the trace record is written, so the record
        // can say how the whole read ended, not how it was about to continue.
        // `via=byname` used to cover both "spelling answered" and "nothing
        // answered", and the difference is exactly the new refusal: a read
        // that skips a rejected name-visible binding and finds nothing else
        // traces `via=unbound`, where the old label asserted the opposite of
        // what happened on the path being debugged.
        let result = match &chosen {
            Ok(Some(i)) => Some(candidates[*i].1),
            Ok(None) => self.get_scoped_fallback(heap, name, scopes),
            Err(_) => None,
        };
        if crate::scope_trace::enabled() {
            use crate::scope_trace::{Op, Outcome};
            let (picked, outcome) = match &chosen {
                Ok(Some(i)) => (Some(candidates[*i].0.clone()), Outcome::Scoped),
                Ok(None) if result.is_some() => (None, Outcome::ByName),
                Ok(None) => (None, Outcome::Unbound),
                // Recorded before it propagates: an ambiguous reference is the
                // most interesting thing that can happen here and used to leave
                // no record at all, the `?` having carried it away.
                Err(_) => (None, Outcome::Ambiguous),
            };
            crate::scope_trace::resolve(
                name,
                scopes,
                candidates.len(),
                picked.as_ref(),
                Op::Get,
                outcome,
            );
        }
        let selected = chosen?.is_some();

        if debug {
            match &result {
                Some(tv) => println!("[ENV]   Result (scoped or fallback): {tv:?}"),
                None => println!("[ENV]   No scoped match and the fallback found nothing"),
            }
        }

        Ok((result, selected))
    }

    /// The by-name fallback for a scoped reference no scoped binding answered.
    ///
    /// Walks as [`get`] does — plain bindings, then the name-only view of
    /// scoped definitions — except that a frame's name-only view is
    /// skipped when this resolution *rejected* the binding behind it.
    /// Reaching by spelling a binding set-of-scopes resolution just refused
    /// would override the rule with the spelling-based capture scope sets
    /// exist to replace; that override was triage family 36's read half. A
    /// plain binding was never a candidate for anything, so falling back to
    /// one is the fallback doing its job rather than overriding a decision.
    ///
    /// The predicate is stated with `is_candidate` rather than as "skip every
    /// visible binding": equivalent on this path, since the resolution that
    /// fell back here saw every scoped binding on this chain. What told the
    /// two apart was a macro-expansion alias, which jumped into another
    /// environment chain this resolution never looked at; #837's second PR
    /// removed it.
    ///
    /// [`get`]: Self::get
    fn get_scoped_fallback(
        &self,
        heap: &HeapCell,
        name: &str,
        scopes: &ScopeSet,
    ) -> Option<TaggedValue> {
        // A loop up the chain, as `get` walks it (#617).
        let mut env = self;
        loop {
            if let Some(tv) = env.local_value(heap, name) {
                return Some(tv);
            }
            if env.has_visible_scoped.get()
                && let Some(i) = env.visible_scoped_index(name)
            {
                let step = env.read_step(heap);
                let table = env.scoped_bindings.borrow();
                // `.get(i)`, as `get` reads the same table — the two copies of
                // this walk must not disagree on out-of-bounds behavior. One
                // shared walk is Track Q's Q7.3; until then they mirror by hand.
                if let Some(binding) = table.get(name).and_then(|bs| bs.get(i)) {
                    // Provably dead on this path today: the fallback only runs
                    // after `resolve_index` returned no candidate over this same
                    // chain, so every scoped binding here already failed
                    // `is_candidate`. Kept as a live arm rather than pruned, with
                    // the invariant asserted, so a future change to the rule (a
                    // visibility filter, an ambiguity-policy change) fails a
                    // debug test loudly instead of silently resurrecting a
                    // rejected binding — which would be family 36 again.
                    debug_assert!(
                        !crate::scope_resolve::is_candidate(&binding.scopes, scopes),
                        "get_scoped_fallback reached a binding of `{name}` that is a \
                         candidate for {scopes} — resolution should have chosen it"
                    );
                    if crate::scope_resolve::is_candidate(&binding.scopes, scopes) {
                        return Some(resolve(step.as_deref(), binding.tagged_value));
                    }
                }
                // Rejected for these scopes: fall through to the parent rather
                // than resurrect it by name.
            }
            env = env.parent.as_deref()?;
        }
    }

    /// Which scoped binding a reference denotes, named by the scope set it
    /// was bound at — `None` when no scoped binding is a candidate and a read
    /// would fall back by name.
    ///
    /// The question [`get_with_scopes`] cannot answer, because it returns a
    /// value, and at desugar time every local binder holds the same
    /// placeholder. A caller *comparing* two references has to know whether
    /// they reach one binding: R7RS §4.3.2 matches a `syntax-rules` literal
    /// that way (`matches_literal` in `patina-macros`).
    ///
    /// A scope set is enough to name the binding. Every binding form mints a
    /// fresh scope for what it binds, so two bindings of one name on a chain
    /// differ in their scopes — except a procedure's formals and its body's
    /// definitions, which share the form's scope from a parent and a child
    /// frame. Every reference that sees the parent's also sees the child's,
    /// so all of them break that tie the same way.
    ///
    /// The walk and the rule are [`get_with_scopes`]'s, so the binding named
    /// here is the one a read of the same reference reaches, and an ambiguous
    /// reference is refused here as it is there. No `scope_trace` record: this
    /// resolves a reference without reading it, and a record of a read that
    /// did not happen would make the trace disagree with the program.
    ///
    /// Borrows `heap` as [`get_with_scopes`] does, since its walk is that
    /// read's.
    ///
    /// [`get_with_scopes`]: Self::get_with_scopes
    pub fn scoped_binding_of(
        &self,
        heap: &HeapCell,
        name: &str,
        scopes: &ScopeSet,
    ) -> Result<Option<ScopeSet>, Box<AmbiguousReference>> {
        if scopes.is_empty() {
            return Ok(None);
        }
        let mut candidates: Vec<(ScopeSet, TaggedValue)> = Vec::new();
        self.collect_scoped_candidates(heap, name, scopes, &mut candidates, false);
        let chosen = crate::scope_resolve::resolve_index(name, scopes, &candidates)?;
        Ok(chosen.map(|index| candidates.swap_remove(index).0))
    }

    /// Locate a scoped macro's binding for a transformer that escapes its
    /// local syntax region (#424). Unlike a runtime lexical variable, this
    /// binding lives in the expansion environment and can be linked by a
    /// relinked mention (`RelinkTarget::ScopedKeyword`, #837).
    ///
    /// `heap` is the one its values live on, which says what is a macro, and
    /// which each namespace's step borrows shared (#834).
    pub fn scoped_macro_binding(
        self: &Rc<Self>,
        heap: &HeapCell,
        name: &str,
        scopes: &ScopeSet,
    ) -> Option<(Rc<Self>, ScopeSet)> {
        let identity = self.scoped_binding_of(heap, name, scopes).ok()??;
        let mut home = self.clone();
        loop {
            if let Some(value) = home.scoped_definition_value(heap, name, &identity) {
                let is_macro = heap.borrow().is_macro(value);
                return is_macro.then_some((home, identity));
            }
            home = home.parent.clone()?;
        }
    }

    /// Whether the name-only view of `name` — what [`get`] answers, and so
    /// what a relinked mention of `name` asked of this environment by name
    /// links (`RelinkTarget::ByName`) — is the *binding* a reference at
    /// `scopes` denotes.
    ///
    /// The definition-environment relinker's question. It links by name, so
    /// it may only link a mention whose own resolution lands where the name
    /// alone does. Comparing the two views' *values* — what it did first —
    /// cannot answer that: two bindings of one spelling that happen to hold
    /// equal values read as one, and the mention is then linked to the
    /// wrong one. A definer macro used twice in a library, each expansion
    /// introducing its own `(define count 0)` beside a generated macro that
    /// bumps it, had both generated macros bumping a single counter from
    /// outside the library; and since the values stop being equal after the
    /// first bump, whether a later use was relinked or refused depended on
    /// what the program had run so far.
    ///
    /// Walks as [`get`] does and stops at the first frame that answers the
    /// name. A plain binding there is what the reference reaches exactly
    /// when no scoped binding claimed it, since [`get_scoped_fallback`]
    /// takes the same walk. A name-visible scoped definition is, when it is
    /// the one resolution chose.
    ///
    /// `Err` as [`scoped_binding_of`] gives it: an ambiguous reference
    /// denotes no binding.
    ///
    /// Borrows `heap` as [`scoped_binding_of`] does; its own walk reads no
    /// value.
    ///
    /// [`get`]: Self::get
    /// [`get_scoped_fallback`]: Self::get_scoped_fallback
    /// [`scoped_binding_of`]: Self::scoped_binding_of
    pub fn name_reaches_binding_of(
        &self,
        heap: &HeapCell,
        name: &str,
        scopes: &ScopeSet,
    ) -> Result<bool, Box<AmbiguousReference>> {
        if scopes.is_empty() {
            // The reference *is* the name-only view.
            return Ok(true);
        }
        let chosen = self.scoped_binding_of(heap, name, scopes)?;
        let mut env = self;
        loop {
            if env.bindings.borrow().slot_of(name).is_some() {
                return Ok(chosen.is_none());
            }
            if let Some(i) = env.visible_scoped_index(name) {
                let table = env.scoped_bindings.borrow();
                let visible = table.get(name).and_then(|bindings| bindings.get(i));
                return Ok(match (visible, &chosen) {
                    (Some(binding), Some(chosen)) => binding.scopes == *chosen,
                    _ => false,
                });
            }
            match env.parent.as_deref() {
                Some(parent) => env = parent,
                // Unbound by name.
                None => return Ok(false),
            }
        }
    }

    /// Every scoped binding of `name` on this chain that is a candidate for a
    /// reference at `ref_scopes`: latest first within a frame, innermost frame
    /// first — the order `resolve_scoped` documents — and, at the root, the
    /// macro-introduced top-level definitions the VM renamed.
    ///
    /// Those last are the same kind of binding as a scoped definition, kept in
    /// a different table. The tree-walker files a macro-introduced top-level
    /// definition in the scoped table when it runs; the VM renames it and
    /// records only its identity ([`define_introduced_global`]), so a walk of
    /// the scoped table alone saw it on one backend and not the other. A later
    /// form's desugar-time reads then disagreed: a generated macro's `cond`
    /// matched a macro-introduced `else` as its literal on the VM only, and
    /// once that was fixed, rejected the same `else` in test position as
    /// "syntax used as a value" on the VM only. They come last, as the oldest,
    /// which is also where `RenameEnv::resolve` puts them. The tree-walker
    /// never records one, so its per-read walk pays an empty-map check.
    ///
    /// Candidacy is tested with the rule's own `is_candidate`, so this is a
    /// filter and not a second copy of the rule; a binding that fails it is
    /// shown neither to the resolver nor to the check, so cloning its scope
    /// set would be waste on a path the tree-walker takes per variable read.
    ///
    /// [`define_introduced_global`]: Self::define_introduced_global
    fn collect_scoped_candidates(
        &self,
        heap: &HeapCell,
        name: &str,
        ref_scopes: &ScopeSet,
        candidates: &mut Vec<(ScopeSet, TaggedValue)>,
        debug: bool,
    ) {
        let mut env = self;
        loop {
            let scoped = env.scoped_bindings.borrow();
            if let Some(bindings) = scoped.get(name) {
                // Each candidate's value is read at the namespace's step,
                // through its record (#834).
                let step = env.read_step(heap);
                // A spelling's index shows only the bindings filed under the
                // reference's scopes, so with one the debug trace lists those.
                env.visit_scoped_candidates(
                    name,
                    bindings,
                    ref_scopes,
                    |_, binding, is_candidate| {
                        if debug {
                            println!(
                                "[ENV]   Candidate {} ⊆ {} : {}",
                                binding.scopes,
                                ref_scopes,
                                if is_candidate { "YES" } else { "NO" }
                            );
                        }
                        if is_candidate {
                            candidates.push((
                                binding.scopes.clone(),
                                resolve(step.as_deref(), binding.tagged_value),
                            ));
                        }
                    },
                );
            }
            drop(scoped);
            match &env.parent {
                Some(parent) => env = parent,
                None => {
                    return env
                        .collect_introduced_globals(heap, name, ref_scopes, candidates, debug);
                }
            }
        }
    }

    /// The root's share of [`collect_scoped_candidates`]: each macro-introduced
    /// top-level definition of `name` the VM renamed, paired with the value its
    /// renamed global holds. One that is recorded but not yet bound — its
    /// defining form was compiled and has not run — is not a binding yet, and
    /// is not a candidate.
    ///
    /// [`collect_scoped_candidates`]: Self::collect_scoped_candidates
    fn collect_introduced_globals(
        &self,
        heap: &HeapCell,
        name: &str,
        ref_scopes: &ScopeSet,
        candidates: &mut Vec<(ScopeSet, TaggedValue)>,
        debug: bool,
    ) {
        // The tree-walker's case, on every scoped read: nothing recorded, so
        // return before `for_each_introduced_candidate` hashes the name.
        if self
            .rare
            .get()
            .is_none_or(|rare| rare.introduced_global_names.borrow().is_empty())
        {
            return;
        }
        // Collected before any value is read, so no borrow of the identity
        // table is held across a read of the bindings.
        let mut found: Vec<(ScopeSet, Rc<str>)> = Vec::new();
        self.for_each_introduced_candidate(name, ref_scopes, |scopes, renamed_to| {
            found.push((scopes.clone(), renamed_to.clone()));
        });
        for (scopes, renamed_to) in found {
            let value = {
                let step = self.borrow_read(heap);
                self.introduced_record(&step, &renamed_to)
                    .map(|record| record.value(&step))
            };
            if debug {
                println!(
                    "[ENV]   Introduced global {} as {} ⊆ {} : {}",
                    name,
                    renamed_to,
                    ref_scopes,
                    if value.is_some() {
                        "YES"
                    } else {
                        "NOT YET BOUND"
                    }
                );
            }
            if let Some(value) = value {
                candidates.push((scopes, value));
            }
        }
    }

    /// Check if a binding exists
    #[allow(dead_code)]
    pub fn has(&self, name: &str) -> bool {
        let mut env = self;
        loop {
            if env.bindings.borrow().slot_of(name).is_some() {
                return true;
            }
            match env.parent.as_deref() {
                Some(parent) => env = parent,
                None => return false,
            }
        }
    }

    /// Get all variable names defined in this environment and parent environments
    ///
    /// Borrows `heap` as [`local_names`](Self::local_names) does, at each
    /// namespace on the chain.
    pub fn get_all_names(&self, heap: &HeapCell) -> Vec<String> {
        let mut names = Vec::new();
        let mut env = Some(self);
        while let Some(current) = env {
            names.extend(current.local_names(heap));
            // Include names from scoped bindings
            names.extend(
                current
                    .scoped_bindings
                    .borrow()
                    .keys()
                    .map(|name| name.to_string()),
            );
            env = current.parent.as_deref();
        }
        names.sort();
        names.dedup();
        names
    }

    /// The names bound in this environment only, in slot order. What an
    /// import set walks when it filters or renames: it moves bindings, so it
    /// has no use for the values `bindings` would read.
    ///
    /// Every slot is a name a program or a library bound. Early binding put
    /// an alias in a slot until 4b.10, which this left out; it links the
    /// binding's record now and names nothing here (#837), and so, since
    /// #837's second PR, does relinking, of a variable or a keyword.
    /// `heap` is read no more, and kept for the raw layer's callers.
    pub fn local_names(&self, _heap: &HeapCell) -> Vec<String> {
        self.bindings
            .borrow()
            .names()
            .map(|name| name.to_string())
            .collect()
    }

    /// Each slot with its name, in slot order.
    fn named_slots(&self) -> Vec<(u32, String)> {
        self.bindings
            .borrow()
            .names()
            .enumerate()
            .map(|(slot, name)| (slot as u32, name.to_string()))
            .collect()
    }

    /// Get all bindings in this environment only (not including parent)
    ///
    /// Returns a vector of (name, TaggedValue) pairs for all bindings defined locally.
    /// This is useful for library imports where we need to iterate over all exports.
    ///
    /// Each value is read as [`slot_value`](Self::slot_value) reads it, at
    /// a namespace's step (#834).
    pub fn bindings(&self, heap: &HeapCell) -> Vec<(String, TaggedValue)> {
        // Names first and values after: an imported binding's value is read
        // from its cell, and that read must not happen under this borrow.
        self.named_slots()
            .into_iter()
            .map(|(slot, name)| (name, self.slot_value(heap, slot)))
            .collect()
    }

    /// Each macro-introduced top-level definition of `name` this namespace
    /// holds a record for (#834): the VM's (the renamed global's, once its
    /// `Define` ran, `introduced.rs`) and the tree-walker's (the
    /// scoped list's entries that are not name-visible and hold no macro,
    /// which leaves the splicing keywords out). Empty for a frame. Reads at
    /// the namespace's step. Raw, for 5c and the tests.
    pub fn introduced_records(&self, heap: &HeapCell, name: &str) -> Vec<IntroducedRecord> {
        let Some(step) = self.read_step(heap) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let entry = |identity: &ScopeSet, record: Record, value: TaggedValue| IntroducedRecord {
            identity: identity.clone(),
            scope: identity.introducing_scope(),
            value,
            record: record.key(),
        };
        if let Some(rare) = self.rare.get() {
            for (identity, renamed) in rare.introduced_global_names.borrow().identities(name) {
                if let Some(record) = self.introduced_record(&step, renamed) {
                    out.push(entry(identity, record, record.value(&step)));
                }
            }
        }
        if let Some(list) = self.scoped_bindings.borrow().get(name) {
            for binding in list.iter().filter(|binding| !binding.visible_by_name) {
                let record = Record::from_word(binding.tagged_value);
                let value = record.value(&step);
                if !step.is_macro(value) {
                    out.push(entry(&binding.scopes, record, value));
                }
            }
        }
        out
    }

    /// The records and own cells this namespace holds, counted from its
    /// tables rather than kept as running sums: for the tests, to check the
    /// sums (`NamespaceCharge`). A frame holds none.
    #[cfg(test)]
    pub(crate) fn recount(&self, heap: &Heap) -> (usize, usize) {
        if !self.is_namespace() {
            return (0, 0);
        }
        let mut records = 0;
        let mut cells = 0;
        let mut tally = |word: TaggedValue| {
            records += 1;
            if Record::from_word(word)
                .cell(heap)
                .owned_by(heap, self.env_id)
            {
                cells += 1;
            }
        };
        for (_, word) in &self.bindings.borrow().slots {
            tally(*word);
        }
        for list in self.scoped_bindings.borrow().values() {
            for binding in list {
                tally(binding.tagged_value);
            }
        }
        // A host namespace's read-through records (#835): records, each
        // over the one free cell, which no namespace owns.
        if let Some(table) = self.rare.get().and_then(|rare| rare.read_through.get()) {
            records += table.borrow().records.len();
        }
        // The renamed globals' (5c.9), a placeholder over its own `UNBOUND`
        // cell among them.
        if let Some(rare) = self.rare.get() {
            for record in rare.introduced_global_names.borrow().records() {
                records += 1;
                cells += usize::from(record.cell(heap).owned_by(heap, self.env_id));
            }
        }
        (records, cells)
    }

    /// The running sums of records and own cells this namespace's charge
    /// keeps, for the tests beside [`recount`](Self::recount).
    #[cfg(test)]
    pub(crate) fn counted(&self) -> (usize, usize) {
        self.rare
            .get()
            .and_then(|rare| rare.namespace.as_ref())
            .map_or((0, 0), |charge| (charge.records.get(), charge.cells.get()))
    }

    /// What a scoped entry of this environment's stands for: in a namespace
    /// the value its record's cell holds, read at the step; in a frame, its
    /// word. For the tests that walk the scoped table.
    #[cfg(test)]
    pub(crate) fn scoped_entry_value(&self, heap: &HeapCell, entry: &ScopedBinding) -> TaggedValue {
        resolve(self.read_step(heap).as_deref(), entry.tagged_value)
    }

    // =========================================================================
    // GC support (see heap/gc.rs and docs/GC_DESIGN.md)
    // =========================================================================

    /// Whether this is a namespace that holds bindings its trace marks
    /// weakly (5c.9, #1055), so that the pass after a major visits it: a
    /// scoped entry, which may be a visible one, or a renamed global. A load
    /// for a frame.
    #[inline]
    pub(crate) fn holds_introduced(&self) -> bool {
        self.is_namespace()
            && (!self.scoped_bindings.borrow().is_empty()
                || self
                    .rare
                    .get()
                    .is_some_and(|rare| rare.introduced_global_names.borrow().holds_records()))
    }

    /// The pass over this namespace after a major (5c.9, #1055; `PRD/GC_PRD.md`
    /// §11.6): drop each definition a macro introduced, and each splicing
    /// keyword, that the marking did not reach. `live` answers for a record:
    /// marked by a link that names it, or because a live holder `carried` its
    /// introducing scope. The tables are cut to what is left, the counts and
    /// the charge given back borrow-free, and the introducing scopes of what
    /// went pushed onto `gone`.
    ///
    /// Not a change of meaning: a reference reaches a definition by its link
    /// or by carrying every scope of its set, and nothing live does either.
    pub(crate) fn release_introduced(
        &self,
        live: &mut dyn FnMut(TaggedValue) -> bool,
        carried: &dyn Fn(ScopeId) -> bool,
        gone: &mut Vec<ScopeId>,
    ) {
        debug_assert!(self.is_namespace());
        let entries = self.release_scoped(live, gone);
        let renamed = self.rare.get().map_or(0, |rare| {
            let mut introduced = rare.introduced_global_names.borrow_mut();
            let (records, (before, after)) = introduced.release(live, carried, gone);
            self.charge_entries(before, after);
            records
        });
        let released = entries + renamed;
        if let Some(charge) = self.rare.get().and_then(|rare| rare.namespace.as_ref())
            && released > 0
        {
            // Each record's cell is this namespace's own: a scoped entry's is
            // made so and never re-pointed, and an import of a renamed
            // global's name takes it to a slot (`bind_cell`).
            charge.let_go(released, released);
            self.settle_charge(charge);
        }
    }

    /// [`release_introduced`](Self::release_introduced) for the scoped
    /// entries: the tree-walker's introduced definitions, and the splicing
    /// `let-syntax` and relinked keywords of either backend. Answers how many
    /// went.
    fn release_scoped(
        &self,
        live: &mut dyn FnMut(TaggedValue) -> bool,
        gone: &mut Vec<ScopeId>,
    ) -> usize {
        let mut released = 0;
        let mut table = self.scoped_bindings.borrow_mut();
        table.retain(|name, list| {
            let mut dead = |entry: &ScopedBinding| entry.weak && !live(entry.tagged_value);
            let Some(first) = list.iter().position(&mut dead) else {
                return true;
            };
            let before = list_bytes(list);
            let mut position = 0;
            list.retain(|entry| {
                let drop = position == first || position > first && dead(entry);
                position += 1;
                if drop {
                    released += 1;
                    gone.extend(entry.scopes.introducing_scope());
                }
                !drop
            });
            list.shrink_to_fit();
            self.charge_entries(before, list_bytes(list));
            self.index_again(name, list);
            !list.is_empty()
        });
        if released > 0 {
            // To twice what is left, by `PlaceholderStore`'s rule: a function
            // of what lives.
            let kept = table.len();
            table.shrink_to(kept * 2);
        }
        released
    }

    /// Index `bindings`, the scoped bindings of `name`, again after some
    /// were dropped, every later one's position having moved; or drop the
    /// index of a list that no longer asks for one ([`indexes`]).
    ///
    /// [`indexes`]: Self::indexes
    fn index_again(&self, name: &str, bindings: &[ScopedBinding]) {
        let Some(rare) = self.rare.get() else {
            return;
        };
        let mut indexes = rare.scoped_index.borrow_mut();
        let Some(index) = indexes.get_mut(name) else {
            return;
        };
        let before = index.buffer_bytes();
        let after = if self.indexes(bindings.len()) {
            *index = ScopeIndex::of(bindings.iter().map(|binding| &binding.scopes));
            index.buffer_bytes()
        } else {
            indexes.remove(name);
            let kept = indexes.len();
            indexes.shrink_to(kept * 2);
            0
        };
        self.charge_entries(before, after);
    }

    /// The parent environment, if any. Used by the GC to walk the chain.
    pub fn parent(&self) -> Option<&Rc<Environment>> {
        self.parent.as_ref()
    }

    /// Stable identity for GC deduplication.
    ///
    /// The struct's own address. An environment is only ever shared by its
    /// `Rc`, never copied — `Environment` is deliberately not `Clone`, since
    /// its binding tables are owned inline — so one address means one
    /// environment, and a collection cannot free one while tracing it.
    pub fn gc_identity(&self) -> usize {
        self as *const Environment as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::new_shared_heap;

    #[test]
    fn test_define_and_get() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        env.define(&heap, "x".to_string(), TaggedValue::fixnum(42));
        assert_eq!(env.get(&heap, "x"), Some(TaggedValue::fixnum(42)));
    }

    #[test]
    fn test_slot_stability_across_redefine() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        env.define(&heap, "x".to_string(), TaggedValue::fixnum(1));
        let slot = env.local_slot("x").unwrap();

        // Redefinition overwrites the slot in place — same index, new value.
        env.define(&heap, "x".to_string(), TaggedValue::fixnum(2));
        assert_eq!(env.local_slot("x"), Some(slot));
        assert_eq!(env.slot_value(&heap, slot), TaggedValue::fixnum(2));

        // set! through the slot API is visible to name lookup and vice versa.
        env.set_slot_value(&heap, slot, TaggedValue::fixnum(3));
        assert_eq!(env.get(&heap, "x"), Some(TaggedValue::fixnum(3)));
        env.set(&heap, "x", TaggedValue::fixnum(4)).unwrap();
        assert_eq!(env.slot_value(&heap, slot), TaggedValue::fixnum(4));

        // New defines append fresh slots without disturbing existing ones.
        env.define(&heap, "y".to_string(), TaggedValue::fixnum(10));
        assert_ne!(env.local_slot("y"), Some(slot));
        assert_eq!(env.slot_value(&heap, slot), TaggedValue::fixnum(4));
    }

    #[test]
    fn test_local_slot_ignores_parent() {
        let heap = new_shared_heap();
        let parent = Rc::new(Environment::with_heap(&heap));
        parent.define(&heap, "x".to_string(), TaggedValue::fixnum(42));
        let child = Environment::child_frame(parent);
        // x resolves via the parent chain but has no local slot in the child.
        assert_eq!(child.get(&heap, "x"), Some(TaggedValue::fixnum(42)));
        assert_eq!(child.local_slot("x"), None);
    }

    #[test]
    fn linear_and_indexed_frames_agree_on_slots() {
        let heap = new_shared_heap();
        // `Bindings` answers by linear scan until a frame passes
        // `LINEAR_MAX`, then by hash index. Only the global environment
        // crosses that line at runtime, and it crosses it during startup,
        // where a name the index misses looks like a missing primitive
        // rather than an indexing bug — so the crossover is pinned here.
        let env = Environment::with_heap(&heap);
        let names: Vec<String> = (0..LINEAR_MAX + 2).map(|i| format!("v{i}")).collect();
        for (i, name) in names.iter().enumerate() {
            env.define(&heap, name.as_str(), TaggedValue::fixnum(i as i64));
        }
        // Every name keeps the slot its insertion order gave it, on both
        // sides of the crossover, and reads through the index agree with the
        // values.
        for (i, name) in names.iter().enumerate() {
            assert_eq!(env.local_slot(name), Some(i as u32), "slot of {name}");
            assert_eq!(env.get(&heap, name), Some(TaggedValue::fixnum(i as i64)));
        }
        // Redefining after the index exists must overwrite in place, not
        // append a second slot the index then shadows.
        env.define(&heap, "v0", TaggedValue::fixnum(99));
        assert_eq!(env.local_slot("v0"), Some(0));
        assert_eq!(env.get(&heap, "v0"), Some(TaggedValue::fixnum(99)));
        assert_eq!(env.bindings(&heap).len(), names.len());
    }

    #[test]
    fn test_env_ids_unique_and_nonzero() {
        let heap = new_shared_heap();
        let a = Rc::new(Environment::with_heap(&heap));
        let b = Environment::with_heap(&heap);
        assert_ne!(a.env_id(), 0);
        assert_ne!(a.env_id(), b.env_id());
        // Sharing an environment is sharing its `Rc`, so an id is stable for
        // every holder of it. `Environment` is deliberately not `Clone`: its
        // binding tables are owned inline rather than behind an `Rc`, so a
        // value copy would be a *fork*, and two environments that disagreed
        // about `x` would both claim to be the one holding it.
        let alias = Rc::clone(&a);
        assert_eq!(alias.env_id(), a.env_id());
    }

    #[test]
    fn test_parent_lookup() {
        let heap = new_shared_heap();
        let parent = Rc::new(Environment::with_heap(&heap));
        parent.define(&heap, "x".to_string(), TaggedValue::fixnum(42));

        let child = Environment::child_frame(parent);
        assert_eq!(child.get(&heap, "x"), Some(TaggedValue::fixnum(42)));
    }

    #[test]
    fn test_bindings() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        env.define(&heap, "x".to_string(), TaggedValue::fixnum(42));
        env.define(&heap, "y".to_string(), TaggedValue::TRUE);
        env.define(&heap, "z".to_string(), TaggedValue::fixnum(100));

        let bindings = env.bindings(&heap);
        assert_eq!(bindings.len(), 3);

        // Check that all bindings are present
        let names: Vec<String> = bindings.iter().map(|(k, _)| k.clone()).collect();
        assert!(names.contains(&"x".to_string()));
        assert!(names.contains(&"y".to_string()));
        assert!(names.contains(&"z".to_string()));

        // Verify values directly as TaggedValues
        for (name, tv) in &bindings {
            match name.as_str() {
                "x" => assert_eq!(*tv, TaggedValue::fixnum(42)),
                "y" => assert_eq!(*tv, TaggedValue::TRUE),
                "z" => assert_eq!(*tv, TaggedValue::fixnum(100)),
                _ => panic!("Unexpected binding: {}", name),
            }
        }
    }

    #[test]
    fn test_bindings_excludes_parent() {
        let heap = new_shared_heap();
        let parent = Rc::new(Environment::with_heap(&heap));
        parent.define(&heap, "x".to_string(), TaggedValue::fixnum(42));
        parent.define(&heap, "y".to_string(), TaggedValue::fixnum(100));

        let child = Environment::child_frame(parent);
        child.define(&heap, "z".to_string(), TaggedValue::TRUE);

        // bindings() should only return local bindings
        let bindings = child.bindings(&heap);
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].0, "z");
        assert_eq!(bindings[0].1, TaggedValue::TRUE);
    }

    #[test]
    fn test_scoped_bindings_basic() {
        let heap = new_shared_heap();
        use crate::scope::ScopeId;

        let env = Environment::with_heap(&heap);
        let s1 = ScopeId(1);
        let scopes = ScopeSet::singleton(s1);

        env.define_with_scopes(
            &heap,
            "x".to_string(),
            scopes.clone(),
            TaggedValue::fixnum(42),
        );

        // Lookup with matching scopes should find the binding
        let result = env.get_with_scopes(&heap, "x", &scopes).unwrap();
        assert_eq!(result, Some(TaggedValue::fixnum(42)));

        // Lookup with superset scopes should also find it (binding.scopes ⊆ ref.scopes)
        let s2 = ScopeId(2);
        let larger_scopes = ScopeSet::from_iter([s1, s2]);
        let result = env.get_with_scopes(&heap, "x", &larger_scopes).unwrap();
        assert_eq!(result, Some(TaggedValue::fixnum(42)));
    }

    #[test]
    fn test_scoped_bindings_hygiene_example() {
        use crate::scope::ScopeId;

        // Simulating:
        // (let ((x 'outer))           ; S1
        //   (let-syntax ((m ...))     ; S2
        //     (let ((x 'inner))       ; S3
        //       (m))))

        let heap = crate::heap::new_shared_heap();
        let env = Environment::with_heap(&heap);
        let s1 = ScopeId(1);
        let s2 = ScopeId(2);
        let s3 = ScopeId(3);

        // Outer x binding: introduced at S1 (Symbol requires heap allocation)
        let outer_x_scopes = ScopeSet::singleton(s1);
        let outer_tv = heap.borrow_mut().intern_symbol("outer");
        env.define_with_scopes(&heap, "x".to_string(), outer_x_scopes.clone(), outer_tv);

        // Inner x binding: inside S1, S2, S3
        let inner_x_scopes = ScopeSet::from_iter([s1, s2, s3]);
        let inner_tv = heap.borrow_mut().intern_symbol("inner");
        env.define_with_scopes(&heap, "x".to_string(), inner_x_scopes.clone(), inner_tv);

        // Free var x in macro m: inside S1, S2 (captured when macro was defined)
        let macro_x_scopes = ScopeSet::from_iter([s1, s2]);

        // Lookup should find outer x, NOT inner x
        let result_tv = env
            .get_with_scopes(&heap, "x", &macro_x_scopes)
            .unwrap()
            .unwrap();
        let name = heap
            .borrow()
            .get_symbol_name(result_tv)
            .map(|s| s.to_string());
        assert_eq!(name.as_deref(), Some("outer"));
    }

    #[test]
    fn test_scoped_bindings_most_specific() {
        let heap = new_shared_heap();
        use crate::scope::ScopeId;

        let env = Environment::with_heap(&heap);
        let s1 = ScopeId(1);
        let s2 = ScopeId(2);

        // Less specific binding
        env.define_with_scopes(
            &heap,
            "x".to_string(),
            ScopeSet::singleton(s1),
            TaggedValue::fixnum(1),
        );

        // More specific binding
        env.define_with_scopes(
            &heap,
            "x".to_string(),
            ScopeSet::from_iter([s1, s2]),
            TaggedValue::fixnum(2),
        );

        // Lookup with {S1, S2} should find the more specific binding
        let lookup_scopes = ScopeSet::from_iter([s1, s2]);
        assert_eq!(
            env.get_with_scopes(&heap, "x", &lookup_scopes).unwrap(),
            Some(TaggedValue::fixnum(2))
        );

        // Lookup with just {S1} should find the less specific binding
        let lookup_scopes_s1 = ScopeSet::singleton(s1);
        assert_eq!(
            env.get_with_scopes(&heap, "x", &lookup_scopes_s1).unwrap(),
            Some(TaggedValue::fixnum(1))
        );
    }

    #[test]
    fn test_scoped_bindings_fallback_to_unmarked() {
        use crate::scope::ScopeId;

        let heap = crate::heap::new_shared_heap();
        let env = Environment::with_heap(&heap);

        // Define an unmarked binding (Symbol requires heap allocation)
        let tv = heap.borrow_mut().intern_symbol("primitive-cons");
        env.define(&heap, "cons".to_string(), tv);

        // Lookup with scopes should fall back to unmarked binding
        let s1 = ScopeId(1);
        let scopes = ScopeSet::singleton(s1);
        let result_tv = env
            .get_with_scopes(&heap, "cons", &scopes)
            .unwrap()
            .unwrap();
        let name = heap
            .borrow()
            .get_symbol_name(result_tv)
            .map(|s| s.to_string());
        assert_eq!(name.as_deref(), Some("primitive-cons"));
    }

    /// Two bindings of one name, neither visible-from the other, are not
    /// resolved to either — they are reported.
    ///
    /// `{S1}` and `{S2}` are both subsets of a `{S1,S2}` reference and are
    /// unordered against each other, so no candidate is the most specific and
    /// there is nothing to return. The old rule broke the tie by scope-set
    /// size and, at equal size, by which environment was walked first: an
    /// answer that depended on insertion order rather than on the program.
    #[test]
    fn two_unordered_bindings_do_not_resolve() {
        let heap = new_shared_heap();
        use crate::scope::ScopeId;

        let env = Environment::with_heap(&heap);
        let (s1, s2) = (ScopeId(1), ScopeId(2));

        env.define_with_scopes(
            &heap,
            "x".to_string(),
            ScopeSet::singleton(s1),
            TaggedValue::fixnum(1),
        );
        env.define_with_scopes(
            &heap,
            "x".to_string(),
            ScopeSet::singleton(s2),
            TaggedValue::fixnum(2),
        );

        let both = ScopeSet::from_iter([s1, s2]);
        let err = env
            .get_with_scopes(&heap, "x", &both)
            .expect_err("neither binding contains the other");
        assert_eq!(err.name, "x");

        // Each is still reachable on its own: ambiguity is a property of the
        // reference, not of the bindings.
        assert_eq!(
            env.get_with_scopes(&heap, "x", &ScopeSet::singleton(s1))
                .unwrap(),
            Some(TaggedValue::fixnum(1))
        );
        assert_eq!(
            env.get_with_scopes(&heap, "x", &ScopeSet::singleton(s2))
                .unwrap(),
            Some(TaggedValue::fixnum(2))
        );
    }
}

#[cfg(test)]
mod scoped_write_tests {
    use super::*;
    use crate::heap::new_shared_heap;

    fn scopes(ids: &[usize]) -> ScopeSet {
        let mut set = ScopeSet::new();
        for id in ids {
            set.add_scope(crate::scope::ScopeId(*id));
        }
        set
    }

    /// #289. Two eligible bindings, neither containing the other: the write
    /// must say *why* it refused, not merely that it did. The variant is the
    /// whole reason this returns `ScopedSetError` rather than a string — the
    /// tree-walker reports one as a syntax error and the other as an
    /// undefined variable — so a test that checked only `is_err` would let
    /// the two be swapped.
    #[test]
    fn an_ambiguous_write_reports_ambiguity() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        env.define_with_scopes(&heap, "x", scopes(&[1]), TaggedValue::fixnum(1));
        env.define_with_scopes(&heap, "x", scopes(&[2]), TaggedValue::fixnum(2));
        match env.set_with_scopes(&heap, "x", &scopes(&[1, 2]), TaggedValue::fixnum(9)) {
            Err(ScopedSetError::Ambiguous(e)) => assert_eq!(e.name, "x"),
            other => panic!("expected an ambiguity, got {other:?}"),
        }
        // And nothing moved.
        assert_eq!(
            env.get_with_scopes(&heap, "x", &scopes(&[1])).unwrap(),
            Some(TaggedValue::fixnum(1))
        );
        assert_eq!(
            env.get_with_scopes(&heap, "x", &scopes(&[2])).unwrap(),
            Some(TaggedValue::fixnum(2))
        );
    }

    /// The other arm: a name nothing binds is undefined, not ambiguous.
    #[test]
    fn a_write_to_nothing_reports_undefined() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        match env.set_with_scopes(&heap, "absent", &scopes(&[1]), TaggedValue::fixnum(9)) {
            Err(ScopedSetError::Undefined(name)) => assert_eq!(name, "absent"),
            other => panic!("expected undefined, got {other:?}"),
        }
    }

    /// Both arms render a sentence, so a caller that formats rather than
    /// matching gets a diagnostic either way.
    #[test]
    fn both_arms_render_a_message() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        let undefined = env
            .set_with_scopes(&heap, "absent", &scopes(&[1]), TaggedValue::fixnum(9))
            .unwrap_err()
            .to_string();
        assert!(undefined.contains("undefined variable"), "{undefined}");
        assert!(undefined.contains("absent"), "{undefined}");

        env.define_with_scopes(&heap, "x", scopes(&[1]), TaggedValue::fixnum(1));
        env.define_with_scopes(&heap, "x", scopes(&[2]), TaggedValue::fixnum(2));
        let ambiguous = env
            .set_with_scopes(&heap, "x", &scopes(&[1, 2]), TaggedValue::fixnum(9))
            .unwrap_err()
            .to_string();
        assert!(ambiguous.contains("ambiguous reference"), "{ambiguous}");
    }

    /// `set` writes a name-visible scoped definition by its name, as the
    /// tree-walker assigns a definition it marks `visible_by_name`: a
    /// namespace's own, the same from a frame below it, and a frame's own.
    /// `get` by the name and `get_with_scopes` at the definition's scopes
    /// read what it wrote, and a scoped definition not visible by name is
    /// not written. The core tests that assigned a scoped definition by
    /// name went through the macro-expansion alias until #837's second PR
    /// deleted it, after which a `set` that skipped this arm passed every
    /// core test (that PR's mutation stage).
    #[test]
    fn set_writes_a_name_visible_scoped_definition_by_name() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        ns.define_scoped_definition(&heap, "vis", scopes(&[2]), TaggedValue::fixnum(4));
        ns.set(&heap, "vis", TaggedValue::fixnum(40)).unwrap();
        assert_eq!(ns.get(&heap, "vis"), Some(TaggedValue::fixnum(40)));
        assert_eq!(
            ns.get_with_scopes(&heap, "vis", &scopes(&[2])).unwrap(),
            Some(TaggedValue::fixnum(40))
        );

        // From a frame below it, by the walk up the chain.
        let frame = Rc::new(Environment::child_frame(Rc::clone(&ns)));
        frame.set(&heap, "vis", TaggedValue::fixnum(41)).unwrap();
        assert_eq!(ns.get(&heap, "vis"), Some(TaggedValue::fixnum(41)));

        // A frame's own.
        frame.define_scoped_definition(&heap, "own", scopes(&[3]), TaggedValue::fixnum(5));
        frame.set(&heap, "own", TaggedValue::fixnum(50)).unwrap();
        assert_eq!(frame.get(&heap, "own"), Some(TaggedValue::fixnum(50)));
        assert_eq!(
            frame.get_with_scopes(&heap, "own", &scopes(&[3])).unwrap(),
            Some(TaggedValue::fixnum(50))
        );

        // One not visible by name is not written.
        ns.define_with_scopes(&heap, "hidden", scopes(&[4]), TaggedValue::fixnum(6));
        assert_eq!(
            ns.set(&heap, "hidden", TaggedValue::fixnum(60)),
            Err("hidden".to_string())
        );
        assert_eq!(
            ns.get_with_scopes(&heap, "hidden", &scopes(&[4])).unwrap(),
            Some(TaggedValue::fixnum(6))
        );
    }
}

#[cfg(test)]
mod introduced_global_tests {
    use super::*;
    use crate::heap::new_shared_heap;

    fn scopes(ids: &[usize]) -> ScopeSet {
        let mut set = ScopeSet::new();
        for id in ids {
            set.add_scope(crate::scope::ScopeId(*id));
        }
        set
    }

    /// Every identity recorded for `name`: the candidates for a reference
    /// carrying every scope these tests use.
    fn recorded(env: &Environment, name: &str) -> Vec<(ScopeSet, Rc<str>)> {
        let every_scope = scopes(&(0..256).collect::<Vec<_>>());
        let mut out = Vec::new();
        env.for_each_introduced_candidate(name, &every_scope, |scopes, renamed| {
            out.push((scopes.clone(), renamed.clone()))
        });
        out.sort_by_key(|(scopes, _)| scopes.len());
        out
    }

    #[test]
    fn a_name_with_no_introduced_definition_yields_nothing() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        env.define_introduced_global("x".into(), scopes(&[1]), "x #1".into());
        assert!(recorded(&env, "y").is_empty());
    }

    /// The property the fix rests on: two expansions of one macro introduce
    /// the same spelling and must stay two bindings. Collapsing them is what
    /// the removed bare-name alias did; scoped references need the identities.
    #[test]
    fn two_expansions_of_one_spelling_are_two_entries() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        env.define_introduced_global("count".into(), scopes(&[1]), "count #1".into());
        env.define_introduced_global("count".into(), scopes(&[2]), "count #2".into());
        let entries = recorded(&env, "count");
        assert_eq!(entries.len(), 2);
        assert!(
            entries
                .iter()
                .any(|(s, n)| *s == scopes(&[1]) && &**n == "count #1")
        );
        assert!(
            entries
                .iter()
                .any(|(s, n)| *s == scopes(&[2]) && &**n == "count #2")
        );
    }

    /// Recording the same identity twice overwrites, so re-compiling one
    /// expansion does not leave two names for one binding.
    #[test]
    fn the_same_identity_recorded_twice_overwrites() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        env.define_introduced_global("count".into(), scopes(&[1, 2]), "stale".into());
        env.define_introduced_global("count".into(), scopes(&[1, 2]), "fresh".into());
        assert_eq!(
            recorded(&env, "count"),
            vec![(scopes(&[1, 2]), Rc::from("fresh"))]
        );
    }

    /// Past `INDEX_ABOVE` the identities are found through their index
    /// (#613): each by its scopes, a reference inside one expansion shown
    /// that expansion's alone, newest first for a reference that sees them
    /// all, and an identity recorded again overwritten in place, before the
    /// index is built and after.
    #[test]
    fn identities_past_the_threshold_are_found_through_the_index() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        let identity = |i: usize| scopes(&[1, 100 + i]);
        for i in 0..20 {
            env.define_introduced_global("count".into(), identity(i), format!("count #{i}").into());
        }
        for i in 0..20 {
            let renamed = env.introduced_global("count", &identity(i));
            assert_eq!(renamed.as_deref(), Some(format!("count #{i}").as_str()));
        }
        let mut found = Vec::new();
        env.for_each_introduced_candidate("count", &scopes(&[1, 105, 250]), |scopes, renamed| {
            found.push((scopes.clone(), renamed.clone()))
        });
        assert_eq!(found, vec![(identity(5), Rc::from("count #5"))]);

        for i in [3, 17] {
            env.define_introduced_global("count".into(), identity(i), "fresh".into());
        }
        assert_eq!(recorded(&env, "count").len(), 20);
        for i in [3, 17] {
            assert_eq!(
                env.introduced_global("count", &identity(i)).as_deref(),
                Some("fresh")
            );
        }

        let every_scope = scopes(&(0..256).collect::<Vec<_>>());
        let mut order = Vec::new();
        env.for_each_introduced_candidate("count", &every_scope, |scopes, _| {
            order.push(scopes.clone())
        });
        assert_eq!(order, (0..20).rev().map(identity).collect::<Vec<_>>());
    }

    /// A child environment does not see them: `introduced_global` and
    /// `for_each_introduced_candidate` read the recording environment's own
    /// table, which is the one a form was compiled in (a namespace of either
    /// kind, a host namespace since #835). Nothing asserts which.
    #[test]
    fn entries_are_local_to_the_environment_that_recorded_them() {
        let heap = new_shared_heap();
        let parent = Rc::new(Environment::with_heap(&heap));
        parent.define_introduced_global("x".into(), scopes(&[1]), "x #1".into());
        let child = Environment::child_frame(Rc::clone(&parent));
        assert!(recorded(&child, "x").is_empty());
        assert_eq!(recorded(&parent, "x").len(), 1);
    }
}

/// A spelling with more scoped bindings than its environment's threshold is
/// read and written through its index (#613). The hygiene properties check
/// the candidate walks against an oracle; these check the exact-set readers,
/// redefinition, and which environments build an index.
#[cfg(test)]
mod scoped_index_tests {
    use super::*;
    use crate::heap::new_shared_heap;

    fn scopes(ids: &[usize]) -> ScopeSet {
        let mut set = ScopeSet::new();
        for id in ids {
            set.add_scope(crate::scope::ScopeId(*id));
        }
        set
    }

    fn n(value: i64) -> TaggedValue {
        TaggedValue::fixnum(value)
    }

    fn indexed_len(env: &Environment, name: &str) -> Option<usize> {
        let len = env.scoped_bindings.borrow().get(name)?.len();
        env.scoped_index(name, len).map(|index| index.len())
    }

    /// Redefinition overwrites in place, before the index is built and after;
    /// a relinked mention's link reads, writes and locates the binding it
    /// names, found through the exact-set readers (`scoped_definition_hit`);
    /// and a reference from one expansion reads its own.
    #[test]
    fn an_indexed_spelling_is_found_by_its_exact_readers() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        let identity = |k: usize| scopes(&[k, 100 + k]);
        for k in 0..12 {
            library.define_with_scopes(&heap, "count", identity(k), n(k as i64));
        }
        library.define_with_scopes(&heap, "count", identity(2), n(-2));
        library.define_with_scopes(&heap, "count", identity(11), n(-11));
        assert_eq!(library.scoped_bindings.borrow()["count"].len(), 12);
        assert_eq!(indexed_len(&library, "count"), Some(12));
        for (k, value) in [(0, 0), (2, -2), (7, 7), (11, -11)] {
            let reference = scopes(&[k, 100 + k, 500]);
            assert_eq!(
                library.get_with_scopes(&heap, "count", &reference).unwrap(),
                Some(n(value))
            );
        }

        let link = |k: usize| {
            let found = IntroducedDefinition::Scoped(identity(k));
            library
                .relink_record(&heap, "count", RelinkTarget::Introduced(&found))
                .expect("the library holds that identity")
        };
        let (oldest, newest) = (link(0), link(11));
        assert_eq!(oldest.value(&heap.borrow()), Some(n(0)));
        assert_eq!(newest.value(&heap.borrow()), Some(n(-11)));
        assert!(oldest.assign(&mut heap.borrow_mut(), n(40)));
        assert!(newest.assign(&mut heap.borrow_mut(), n(41)));
        assert_eq!(
            library.scoped_definition_value(&heap, "count", &identity(0)),
            Some(n(40))
        );
        assert_eq!(
            library.scoped_definition_value(&heap, "count", &identity(11)),
            Some(n(41))
        );
        // Each link locates the cell its definition's record names (#834).
        let located = |link: BindingLink| link.record().cell(&heap.borrow()).location();
        let definition = |k| library.scoped_definition_location(&heap, "count", &identity(k));
        assert!(matches!(located(oldest), BindingLocation::Cell(..)));
        assert_eq!(Some(located(oldest)), definition(0));
        assert_eq!(Some(located(newest)), definition(11));
        assert_ne!(located(oldest), located(newest));

        library
            .set_with_scopes(&heap, "count", &scopes(&[4, 104, 500]), n(44))
            .unwrap();
        assert_eq!(
            library.scoped_definition_value(&heap, "count", &identity(4)),
            Some(n(44))
        );
        assert_eq!(library.scoped_bindings.borrow()["count"].len(), 12);
    }

    /// A namespace indexes a spelling past `INDEX_ABOVE`; a frame only past
    /// `FRAME_INDEX_ABOVE`, so a call binding nine parameters of one
    /// spelling, as a nine-formal `let-values` does, builds no index and no
    /// out-of-line tables.
    #[test]
    fn a_frame_is_indexed_only_past_its_own_threshold() {
        let heap = new_shared_heap();
        let root = Rc::new(Environment::with_heap(&heap));
        for k in 0..=INDEX_ABOVE {
            root.define_with_scopes(&heap, "x", scopes(&[k + 1]), n(k as i64));
        }
        assert_eq!(indexed_len(&root, "x"), Some(INDEX_ABOVE + 1));

        let frame = Environment::child_frame(Rc::clone(&root));
        for k in 0..=INDEX_ABOVE {
            frame.define_with_scopes(&heap, "x", scopes(&[1000 + k]), n(k as i64));
        }
        assert_eq!(indexed_len(&frame, "x"), None);
        assert!(frame.rare.get().is_none());
        for k in INDEX_ABOVE + 1..FRAME_INDEX_ABOVE {
            frame.define_with_scopes(&heap, "x", scopes(&[1000 + k]), n(k as i64));
        }
        assert_eq!(frame.scoped_bindings.borrow()["x"].len(), FRAME_INDEX_ABOVE);
        assert_eq!(indexed_len(&frame, "x"), None);
        frame.define_with_scopes(&heap, "x", scopes(&[5000]), n(-1));
        assert_eq!(indexed_len(&frame, "x"), Some(FRAME_INDEX_ABOVE + 1));
        assert_eq!(
            frame
                .get_with_scopes(&heap, "x", &scopes(&[1003, 9999]))
                .unwrap(),
            Some(n(3))
        );
        assert_eq!(
            frame.get_with_scopes(&heap, "x", &scopes(&[5000])).unwrap(),
            Some(n(-1))
        );
    }

    /// A host namespace indexes a spelling past `INDEX_ABOVE`, as every
    /// namespace does, and not at a frame's threshold (the owner's ruling (a)
    /// of 2026-11-07 on #835's question 2); the index is charged with the
    /// rest of its tables.
    #[test]
    fn a_host_namespace_is_indexed_at_the_namespace_threshold() {
        let heap = new_shared_heap();
        let root = Rc::new(Environment::with_heap(&heap));
        let host = Environment::host_namespace(Rc::clone(&root));
        assert!(!host.indexes(INDEX_ABOVE) && host.indexes(INDEX_ABOVE + 1));
        for k in 0..INDEX_ABOVE {
            host.define_with_scopes(&heap, "x", scopes(&[k + 1]), n(k as i64));
        }
        assert_eq!(indexed_len(&host, "x"), None);
        let unindexed = host.charged_bytes().unwrap();
        host.define_with_scopes(&heap, "x", scopes(&[100]), n(-1));
        assert_eq!(indexed_len(&host, "x"), Some(INDEX_ABOVE + 1));
        assert!(
            host.charged_bytes().unwrap() > unindexed,
            "the index is charged"
        );
        assert_eq!(
            host.get_with_scopes(&heap, "x", &scopes(&[3, 9999]))
                .unwrap(),
            Some(n(2))
        );
        assert_eq!(
            host.get_with_scopes(&heap, "x", &scopes(&[100])).unwrap(),
            Some(n(-1))
        );
    }
}

/// `name_reaches_binding_of` answers by *binding*. Every case here holds the
/// same value in both bindings on purpose: comparing values is what the
/// relinker did first, and it called these one binding.
#[cfg(test)]
mod name_view_tests {
    use super::*;
    use crate::heap::new_shared_heap;

    fn scopes(ids: &[usize]) -> ScopeSet {
        let mut set = ScopeSet::new();
        for id in ids {
            set.add_scope(crate::scope::ScopeId(*id));
        }
        set
    }

    /// One value for every binding, so nothing here can be told apart by it.
    fn zero() -> TaggedValue {
        TaggedValue::fixnum(0)
    }

    fn reaches(heap: &SharedHeap, env: &Environment, name: &str, ids: &[usize]) -> bool {
        env.name_reaches_binding_of(heap, name, &scopes(ids))
            .expect("not ambiguous")
    }

    /// For two name-visible scoped definitions, the name means the most
    /// recent. Introduced definitions no longer use this view (#427).
    #[test]
    fn the_name_reaches_only_the_latest_of_two_introduced_definitions() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        env.define_scoped_definition(&heap, "count", scopes(&[1]), zero());
        env.define_scoped_definition(&heap, "count", scopes(&[2]), zero());
        assert!(!reaches(&heap, &env, "count", &[1]));
        assert!(reaches(&heap, &env, "count", &[2]));
    }

    /// A plain definition beside an introduced one takes the name, so the
    /// name reaches what an unscoped mention means and not what a mention
    /// carrying the introducing expansion's scope means.
    #[test]
    fn a_plain_sibling_takes_the_name_from_an_introduced_definition() {
        let heap = new_shared_heap();
        let env = Environment::with_heap(&heap);
        env.define(&heap, "x", zero());
        env.define_scoped_definition(&heap, "x", scopes(&[1]), zero());
        assert!(!reaches(&heap, &env, "x", &[1]));
        assert!(reaches(&heap, &env, "x", &[]));
        // Scopes no binding claims fall back to the plain one, as a read does.
        assert!(reaches(&heap, &env, "x", &[7]));
    }

    /// A child frame that binds nothing of the name defers to its parent.
    #[test]
    fn the_walk_continues_into_the_parent() {
        let heap = new_shared_heap();
        let parent = Rc::new(Environment::with_heap(&heap));
        parent.define(&heap, "x", zero());
        parent.define_scoped_definition(&heap, "x", scopes(&[1]), zero());
        let child = Environment::child_frame(parent);
        assert!(!reaches(&heap, &child, "x", &[1]));
        assert!(reaches(&heap, &child, "x", &[2]));
    }
}

#[cfg(test)]
#[path = "hygiene_properties.rs"]
mod hygiene_properties;

/// Import `source_name` from `source` into `env` as `name`, as a library's
/// export is imported: `env` takes the cell `source`'s binding names
/// (`cell_of`, `import_cell`; #834). For the tests that imported with
/// `share_binding` before binding records.
#[cfg(test)]
fn share(
    heap: &SharedHeap,
    env: &Environment,
    name: &str,
    source: &Environment,
    source_name: &str,
) {
    let cell = source
        .cell_of(heap, source_name)
        .unwrap_or_else(|| panic!("`{source_name}` names no cell"));
    env.import_cell(heap, name, cell);
}

/// What an import installs (#406): the library's location, not a copy of what
/// it held. `tests/scheme/stdlib/library-bindings.scm` says the same from
/// Scheme, with Gauche arbitrating; these pin the parts only Rust can see —
/// which records name the library's cell, which copy, and that an importer
/// holds a cell and no environment (#834).
#[cfg(test)]
mod shared_binding_tests {
    use super::*;
    use crate::heap::new_shared_heap;

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    /// A library environment holding `count`, and an importer on its heap.
    fn library_and_importer(heap: &SharedHeap) -> (Rc<Environment>, Rc<Environment>) {
        let library = Rc::new(Environment::with_heap(heap));
        library.define(heap, "count", n(0));
        let importer = Rc::new(Environment::with_heap(heap));
        (library, importer)
    }

    /// The environments the collector is shown from `env`, by its trace and
    /// as its parent. None of these tests gives an importer a parent, and an
    /// import is a cell, not an edge to its library (#834), so there are
    /// none.
    fn edges_to_environments(env: &Environment) -> Vec<*const Environment> {
        /// Records the environments it is given, in its walk state, which
        /// queues every distinct one and is never drained, and ignores the
        /// rest.
        #[derive(Default)]
        struct Envs(crate::TreeWalks);
        // SAFETY: test-only. It stores into no slot, answers its own walk
        // state, and lends no heap.
        unsafe impl patina_gc::SlotVisitor<crate::CoreModel> for Envs {
            fn slot(&mut self, _: &crate::HeapSlot) {}
            fn pinned(&mut self, _: crate::Word) {}
            fn host(&mut self, _: crate::heap::HostId) {
                unreachable!("an environment's trace reports no host payload")
            }
            fn ephemeron(&mut self, _: crate::Address, _: &crate::HeapSlot, _: &crate::HeapSlot) {
                unreachable!("an environment's trace reports no ephemeron")
            }
            fn walks(&mut self) -> &mut crate::TreeWalks {
                &mut self.0
            }
        }
        let mut envs = Envs::default();
        env.trace(&mut envs);
        let mut edges: Vec<_> = envs.0.queued_envs().iter().map(Rc::as_ptr).collect();
        edges.extend(env.parent().map(Rc::as_ptr));
        edges
    }

    #[test]
    fn a_shared_binding_reads_what_its_owner_holds_now() {
        let heap = new_shared_heap();
        let (library, importer) = library_and_importer(&heap);
        share(&heap, &importer, "count", &library, "count");
        library.set(&heap, "count", n(2)).unwrap();

        assert_eq!(importer.get(&heap, "count"), Some(n(2)));
        // Every read, not only `get`: by slot, whose record is what a VM link
        // table links (#836), a scoped reference falls back by name, and an
        // import set enumerates.
        let slot = importer.local_slot("count").unwrap();
        assert_eq!(importer.slot_value(&heap, slot), n(2));
        assert_eq!(
            importer
                .get_with_scopes(&heap, "count", &ScopeSet::new())
                .unwrap(),
            Some(n(2))
        );
        assert_eq!(importer.bindings(&heap), vec![("count".to_string(), n(2))]);
    }

    #[test]
    fn a_write_to_a_shared_binding_lands_in_its_owner() {
        let heap = new_shared_heap();
        let (library, importer) = library_and_importer(&heap);
        share(&heap, &importer, "count", &library, "count");

        importer.set(&heap, "count", n(10)).unwrap();
        assert_eq!(library.get(&heap, "count"), Some(n(10)));

        let slot = importer.local_slot("count").unwrap();
        importer.set_slot_value(&heap, slot, n(11));
        assert_eq!(library.get(&heap, "count"), Some(n(11)));
        assert_eq!(importer.get(&heap, "count"), Some(n(11)));
    }

    #[test]
    fn a_definition_over_a_shared_binding_is_the_importers_own() {
        let heap = new_shared_heap();
        let (library, importer) = library_and_importer(&heap);
        share(&heap, &importer, "count", &library, "count");
        let slot = importer.local_slot("count").unwrap();

        importer.define(&heap, "count", n(99));
        assert_eq!(importer.get(&heap, "count"), Some(n(99)));
        assert_eq!(library.get(&heap, "count"), Some(n(0)));
        // In place, which is what the VM's link tables rest on (#836).
        assert_eq!(importer.local_slot("count"), Some(slot));

        // And it stays the importer's: a later write goes no further.
        importer.set(&heap, "count", n(100)).unwrap();
        assert_eq!(library.get(&heap, "count"), Some(n(0)));
    }

    #[test]
    fn sharing_over_a_definition_replaces_it_in_place() {
        let heap = new_shared_heap();
        let (library, importer) = library_and_importer(&heap);
        importer.define(&heap, "count", n(7));
        let slot = importer.local_slot("count").unwrap();

        share(&heap, &importer, "count", &library, "count");
        assert_eq!(importer.local_slot("count"), Some(slot));
        assert_eq!(importer.slot_value(&heap, slot), n(0));
    }

    #[test]
    fn a_re_export_forwards_to_the_owner_and_not_to_the_library_between() {
        let heap = new_shared_heap();
        let (library, relay) = library_and_importer(&heap);
        share(&heap, &relay, "relayed", &library, "count");
        let importer = Rc::new(Environment::with_heap(&heap));
        share(&heap, &importer, "again", &relay, "relayed");

        library.set(&heap, "count", n(3)).unwrap();
        assert_eq!(importer.get(&heap, "again"), Some(n(3)));

        // One hop: the relay can go back to being its own binding without the
        // importer noticing.
        relay.define(&heap, "relayed", n(-1));
        library.set(&heap, "count", n(4)).unwrap();
        assert_eq!(importer.get(&heap, "again"), Some(n(4)));

        // The importer holds the library's cell, and no environment.
        assert_eq!(
            edges_to_environments(&importer),
            Vec::<*const Environment>::new()
        );
        assert_eq!(
            importer.binding_location(&heap, "again"),
            library.binding_location(&heap, "count")
        );
    }

    #[test]
    fn a_staging_environment_carries_a_binding_without_owning_it() {
        let heap = new_shared_heap();
        let (library, importer) = library_and_importer(&heap);
        // A staging frame, as the desugarer stages an import over the
        // environment it then copies into.
        let staging = Rc::new(Environment::child_frame(Rc::clone(&importer)));
        share(&heap, &staging, "count", &library, "count");
        // A binding of the staging frame's own, given its value outright.
        staging.define(&heap, "loose", n(5));

        assert!(importer.copy_binding(&heap, "c:count", &staging, "count"));
        assert!(importer.copy_binding(&heap, "c:loose", &staging, "loose"));
        assert!(!importer.copy_binding(&heap, "c:absent", &staging, "absent"));
        assert_eq!(importer.get(&heap, "c:absent"), None);

        library.set(&heap, "count", n(2)).unwrap();
        assert_eq!(importer.get(&heap, "c:count"), Some(n(2)));

        // A value, not a binding of an environment about to be dropped; and
        // the staged import arrived as the library's cell.
        staging.set(&heap, "loose", n(6)).unwrap();
        assert_eq!(importer.get(&heap, "c:loose"), Some(n(5)));
        assert_eq!(
            importer.binding_location(&heap, "c:count"),
            library.binding_location(&heap, "count")
        );
        assert_eq!(
            edges_to_environments(&importer),
            Vec::<*const Environment>::new()
        );
    }

    #[test]
    fn a_re_exported_binding_is_one_location_whoever_assigns_and_whenever() {
        let heap = new_shared_heap();
        // `primitives` stands for a library registered from Rust, `base` for
        // the Scheme library that re-exports it. A first version copied such
        // a binding down the chain, and an importer then saw a library's
        // assignment only if the import happened to come after it.
        let (primitives, base) = library_and_importer(&heap);
        share(&heap, &base, "count", &primitives, "count");
        let early = Rc::new(Environment::with_heap(&heap));
        share(&heap, &early, "count", &base, "count");

        base.set(&heap, "count", n(50)).unwrap();
        let late = Rc::new(Environment::with_heap(&heap));
        share(&heap, &late, "count", &base, "count");

        for env in [&primitives, &base, &early, &late] {
            assert_eq!(env.get(&heap, "count"), Some(n(50)));
        }
        early.set(&heap, "count", n(51)).unwrap();
        for env in [&primitives, &base, &early, &late] {
            assert_eq!(env.get(&heap, "count"), Some(n(51)));
        }
    }

    #[test]
    fn a_name_the_source_does_not_bind_plainly_is_left_to_the_caller() {
        let heap = new_shared_heap();
        let (library, importer) = library_and_importer(&heap);
        assert_eq!(library.cell_of(&heap, "missing"), None);
        assert_eq!(importer.get(&heap, "missing"), None);

        // A parent's binding is not the source's own location to share.
        let child = Rc::new(Environment::child_frame(Rc::clone(&library)));
        assert_eq!(child.cell_of(&heap, "count"), None);
        // Nor is a frame's own binding a cell.
        child.define(&heap, "own", n(1));
        assert_eq!(child.cell_of(&heap, "own"), None);
    }

    /// A namespace's own cell imported under another name is copied: two
    /// names of one namespace never share a cell, or a later `define` of
    /// either would assign both. Imported under its own name, it is left
    /// alone.
    #[test]
    fn an_own_cell_imported_under_another_name_is_copied() {
        let heap = new_shared_heap();
        let (library, _) = library_and_importer(&heap);
        share(&heap, &library, "count", &library, "count");
        share(&heap, &library, "also", &library, "count");
        assert_eq!(library.get(&heap, "count"), Some(n(0)));
        assert_eq!(library.get(&heap, "also"), Some(n(0)));
        assert_ne!(
            library.binding_location(&heap, "also"),
            library.binding_location(&heap, "count")
        );
        library.define(&heap, "also", n(1));
        assert_eq!(library.get(&heap, "count"), Some(n(0)));
        assert_eq!(library.recount(&heap.borrow()), library.counted());
        assert_eq!(
            edges_to_environments(&library),
            Vec::<*const Environment>::new(),
            "a self-reference would leak the environment"
        );
    }

    /// An importer holds the library's cell, not the library (#834): its
    /// trace shows the collector no environment, and each word it pins is a
    /// record naming the library's cell. So once the library drops, a
    /// collection rooted at the importer alone keeps the cell and its value,
    /// where an import owner kept the whole library before.
    #[test]
    fn an_importer_holds_the_cell_and_not_the_library() {
        use crate::heap::sentinels::Sentinels;
        use crate::heap::trace_sentinels::collect_only;

        /// The pinned words a trace shows, and in its walk state, never
        /// drained, the environments.
        #[derive(Default)]
        struct Shown {
            pinned: Vec<TaggedValue>,
            walks: crate::TreeWalks,
        }
        // SAFETY: test-only. It stores into no slot, answers its own walk
        // state, and lends no heap.
        unsafe impl patina_gc::SlotVisitor<crate::CoreModel> for Shown {
            fn slot(&mut self, slot: &crate::HeapSlot) {
                // SAFETY: the word the trace's cell holds, one core made.
                self.pinned
                    .push(unsafe { TaggedValue::from_word(slot.load()) });
            }
            fn pinned(&mut self, word: crate::Word) {
                // SAFETY: a value's word, which the trace made with
                // `to_word`.
                self.pinned.push(unsafe { TaggedValue::from_word(word) });
            }
            fn host(&mut self, _: crate::heap::HostId) {
                unreachable!("an environment's trace reports no host payload")
            }
            fn ephemeron(&mut self, _: crate::Address, _: &crate::HeapSlot, _: &crate::HeapSlot) {
                unreachable!("an environment's trace reports no ephemeron")
            }
            fn walks(&mut self) -> &mut crate::TreeWalks {
                &mut self.walks
            }
        }

        let heap = new_shared_heap();
        let mut s = Sentinels::new(&mut heap.borrow_mut());
        let value = s.pair(&mut heap.borrow_mut(), "the library's cell's value");
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "count", value);
        let cell = library.cell_of(&heap, "count").unwrap();
        let importer = Rc::new(Environment::with_heap(&heap));
        share(&heap, &importer, "count", &library, "count");

        let mut shown = Shown::default();
        // The environment's own trace, not its `Rc`'s, which is the edge.
        Environment::trace(&importer, &mut shown);
        assert!(
            shown.walks.queued_envs().is_empty(),
            "an import is no edge to its library"
        );
        assert_eq!(
            shown.pinned.len(),
            1,
            "the import's record: {:?}",
            shown.pinned
        );
        {
            let h = heap.borrow();
            for &word in &shown.pinned {
                assert!(
                    Record::is_record(word),
                    "a namespace's slot holds a record: {word:?}"
                );
                assert_eq!(Record::from_word(word).cell(&h), cell);
            }
        }

        drop(library);
        assert_eq!(heap.borrow().namespaces(), 1, "the library dropped");
        collect_only(&mut heap.borrow_mut(), |visitor| {
            crate::heap::walks::env(visitor, &importer)
        });
        s.assert_survived(&heap.borrow());
        assert_eq!(importer.get(&heap, "count"), Some(value));
        assert_eq!(importer.cell_of(&heap, "count"), Some(cell));
    }

    /// A definition over an import re-points the importer's record at a cell
    /// of its own (#834): the slot keeps its word, the same record, which is
    /// what the VM's link tables rest on (#836), and the library's cell
    /// keeps the library's value.
    #[test]
    fn a_define_over_an_import_repoints_its_record() {
        let heap = new_shared_heap();
        let (library, importer) = library_and_importer(&heap);
        share(&heap, &importer, "count", &library, "count");
        let library_cell = library.cell_of(&heap, "count").unwrap();
        let slot = importer.local_slot("count").unwrap();
        let record = importer.local_record("count").unwrap();
        let word = importer.bindings.borrow().read_slot(slot);
        assert_eq!(record.cell(&heap.borrow()), library_cell);

        importer.define(&heap, "count", n(99));

        assert_eq!(importer.local_slot("count"), Some(slot));
        assert_eq!(importer.local_record("count"), Some(record));
        assert_eq!(
            importer.bindings.borrow().read_slot(slot),
            word,
            "the slot's word is unchanged"
        );
        {
            let h = heap.borrow();
            assert_eq!(record.value(&h), n(99));
            let own = record.cell(&h);
            assert_ne!(own, library_cell, "re-pointed");
            assert!(own.owned_by(&h, importer.env_id()), "at a cell of its own");
            assert_eq!(library_cell.value(&h), n(0));
        }
        assert_eq!(library.get(&heap, "count"), Some(n(0)));
        assert_eq!(importer.recount(&heap.borrow()), importer.counted());
    }
}

/// `binding_location` answers "is this one binding?" across environments,
/// which a comparison of values cannot (#407).
#[cfg(test)]
mod binding_location_tests {
    use super::*;
    use crate::heap::new_shared_heap;

    fn zero() -> TaggedValue {
        TaggedValue::fixnum(0)
    }

    #[test]
    fn equal_values_in_two_environments_are_two_locations() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "X", zero());
        let program = Rc::new(Environment::with_heap(&heap));
        program.define(&heap, "X", zero());

        assert_eq!(library.get(&heap, "X"), program.get(&heap, "X"));
        assert_ne!(
            library.binding_location(&heap, "X"),
            program.binding_location(&heap, "X")
        );
        assert_eq!(program.binding_location(&heap, "missing"), None);
    }

    #[test]
    fn an_import_is_its_librarys_location_by_any_route_and_any_name() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "X", zero());
        let relay = Rc::new(Environment::with_heap(&heap));
        share(&heap, &relay, "relayed", &library, "X");
        let program = Rc::new(Environment::with_heap(&heap));
        share(&heap, &program, "direct", &library, "X");
        share(&heap, &program, "through-relay", &relay, "relayed");

        let home = library.binding_location(&heap, "X");
        assert!(home.is_some());
        assert_eq!(program.binding_location(&heap, "direct"), home);
        assert_eq!(program.binding_location(&heap, "through-relay"), home);
        assert_eq!(relay.binding_location(&heap, "relayed"), home);

        // Defined over, it is the program's own again.
        program.define(&heap, "direct", zero());
        assert_ne!(program.binding_location(&heap, "direct"), home);
    }

    #[test]
    fn the_walk_is_gets_walk() {
        let heap = new_shared_heap();
        let root = Rc::new(Environment::with_heap(&heap));
        root.define(&heap, "X", zero());
        let child = Rc::new(Environment::child_frame(Rc::clone(&root)));
        // Through the parent.
        assert_eq!(
            child.binding_location(&heap, "X"),
            root.binding_location(&heap, "X")
        );
        // A name bound nowhere is nothing, to both.
        assert_eq!(child.get(&heap, "nowhere"), None);
        assert_eq!(child.binding_location(&heap, "nowhere"), None);

        // A plain binding wins over a parent's, as it does for `get`.
        child.define(&heap, "X", zero());
        assert_ne!(
            child.binding_location(&heap, "X"),
            root.binding_location(&heap, "X")
        );
    }

    #[test]
    fn a_macro_introduced_definition_has_a_location_of_its_own() {
        let heap = new_shared_heap();
        let env = Rc::new(Environment::with_heap(&heap));
        let scopes = ScopeSet::from_iter([crate::scope::ScopeId(1)]);
        env.define_scoped_definition(&heap, "X", scopes, zero());
        let other = Rc::new(Environment::with_heap(&heap));
        other.define(&heap, "X", zero());

        // `get` reaches it by name where nothing plain has the name, and then
        // it is that definition, not whatever else holds an equal value.
        assert_eq!(env.get(&heap, "X"), Some(zero()));
        // A namespace's scoped entry is a record over a cell (#834).
        let here = env.binding_location(&heap, "X");
        assert!(matches!(here, Some(BindingLocation::Cell(..))));
        assert_ne!(here, other.binding_location(&heap, "X"));

        // A plain binding of the name takes the by-name view, as it does for
        // `get`, and is a cell of its own.
        env.define(&heap, "X", zero());
        let plain = env.binding_location(&heap, "X");
        assert!(matches!(plain, Some(BindingLocation::Cell(..))));
        assert_ne!(plain, here);
    }

    /// `binding_hit` is `binding_location`'s walk (#837): on each shape the
    /// tests above locate, its hit is the kind the step found, and the
    /// location `binding_location` answers is the one each shape's binding
    /// is, computed without the walk: the library's cell for its own name
    /// and an import of it; the frame's id and slot for its own binding, and
    /// its id, spelling and place for its scoped definition.
    /// (`binding_location` is the hit's location by construction, so the
    /// expectations are what make this a test of its answers.)
    #[test]
    fn binding_hit_finds_what_binding_location_locates() {
        let heap = new_shared_heap();
        let located = |env: &Environment, name: &str, expected: Option<BindingLocation>| {
            assert_eq!(env.binding_location(&heap, name), expected, "{name}");
            env.binding_hit(name)
        };
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "X", zero());
        let scopes = ScopeSet::from_iter([crate::scope::ScopeId(1)]);
        library.define_scoped_definition(&heap, "S", scopes.clone(), zero());
        let program = Rc::new(Environment::with_heap(&heap));
        share(&heap, &program, "imported", &library, "X");
        let x = Some(library.cell_of(&heap, "X").unwrap().location());

        // A namespace's own binding, and its import: the record in its slot.
        let own = library.local_record("X").unwrap();
        assert_eq!(
            located(&library, "X", x.clone()),
            Some(BindingHit::Record(own))
        );
        let import = program.local_record("imported").unwrap();
        assert_eq!(
            located(&program, "imported", x.clone()),
            Some(BindingHit::Record(import))
        );
        assert_ne!(import, own, "two records over one cell");
        // The scoped entry's cell, by the name-only view of the namespace's
        // scoped entry: a cell, not `X`'s.
        let s = library.binding_location(&heap, "S");
        assert!(matches!(s, Some(BindingLocation::Cell(_))), "{s:?}");
        assert_ne!(s, x);
        assert!(matches!(
            located(&library, "S", s),
            Some(BindingHit::Record(_))
        ));
        // A miss.
        assert_eq!(located(&program, "missing", None), None);

        // A frame's own binding, its scoped definition, and its import,
        // through a child frame.
        let frame = Rc::new(Environment::child_frame(Rc::clone(&program)));
        frame.define(&heap, "local", zero());
        frame.define_scoped_definition(&heap, "T", scopes, zero());
        frame.import_cell(&heap, "f-imported", library.cell_of(&heap, "X").unwrap());
        let child = Rc::new(Environment::child_frame(Rc::clone(&frame)));
        let id = frame.env_id();
        assert!(matches!(
            located(&child, "local", Some(BindingLocation::Slot(id, 0))),
            Some(BindingHit::Frame(BindingLocation::Slot(..)))
        ));
        assert!(matches!(
            located(
                &child,
                "T",
                Some(BindingLocation::Scoped(id, "T".into(), 0))
            ),
            Some(BindingHit::Frame(BindingLocation::Scoped(..)))
        ));
        assert_eq!(
            located(&child, "f-imported", x.clone()),
            Some(BindingHit::FrameImport(
                library.cell_of(&heap, "X").unwrap()
            ))
        );
        // And the walk goes on up to the namespace.
        assert_eq!(
            located(&child, "imported", x),
            Some(BindingHit::Record(import))
        );
    }

    /// `binding_location` locates a namespace's hit under the debug check
    /// that the heap it borrows is the one the namespace's values live on,
    /// as the walk did before `binding_hit` (#837), so a caller that passes
    /// another heap's borrow is stopped there rather than reading a record
    /// on the wrong heap.
    #[test]
    #[cfg_attr(not(debug_assertions), ignore = "a debug assertion")]
    fn binding_location_checks_the_heap_it_borrows() {
        let heap = new_shared_heap();
        let other = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "X", zero());
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            library.binding_location(&other, "X")
        }))
        .expect_err("another heap's borrow");
        let message = (refused.downcast_ref::<&str>().copied())
            .or_else(|| refused.downcast_ref::<String>().map(String::as_str))
            .unwrap_or_default();
        assert!(
            message.contains("a namespace step with another heap's borrow"),
            "{message}"
        );
    }
}

/// An early-bound reference's link (#837): the record its macro
/// environment's walk finds (the owner's ruling E1 of 2026-11-12), and the
/// query that decides whether the use site imported it.
#[cfg(test)]
mod early_link_tests {
    use super::*;
    use crate::heap::new_shared_heap;

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    /// A library binding `count`, and a program importing it.
    fn library_and_program(heap: &SharedHeap) -> (Rc<Environment>, Rc<Environment>) {
        let library = Rc::new(Environment::with_heap(heap));
        library.define(heap, "count", n(0));
        let program = Rc::new(Environment::with_heap(heap));
        share(heap, &program, "count", &library, "count");
        (library, program)
    }

    /// Only a namespace's import of the location answers: not its own
    /// binding, not a name it lacks, not an import it has defined over
    /// since, not a frame's import, and not an import of another location.
    #[test]
    fn only_an_import_is_linked_early() {
        let heap = new_shared_heap();
        let (library, program) = library_and_program(&heap);
        let (location, _) = library.early_link(&heap, "count").unwrap();
        assert_eq!(
            Some(location.clone()),
            library.binding_location(&heap, "count")
        );
        assert!(program.imports_location(&heap, "count", &location));

        assert!(
            !library.imports_location(&heap, "count", &location),
            "the library's own binding"
        );
        assert!(!program.imports_location(&heap, "missing", &location));
        library.define(&heap, "other", n(1));
        share(&heap, &program, "other", &library, "other");
        assert!(
            !program.imports_location(&heap, "other", &location),
            "an import of another location"
        );
        let frame = Rc::new(Environment::child_frame(Rc::clone(&program)));
        frame.import_cell(&heap, "count", library.cell_of(&heap, "count").unwrap());
        assert!(
            !frame.imports_location(&heap, "count", &location),
            "a frame's import holds no record"
        );
        program.define(&heap, "count", n(100));
        assert!(
            !program.imports_location(&heap, "count", &location),
            "defined over since"
        );
    }

    /// A location imported under two names links one location under E1,
    /// through two records: each name's own (§16's amendment 3). The use
    /// site answers for each name.
    #[test]
    fn a_location_under_two_names_links_one_location() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "count", n(0));
        let relay = Rc::new(Environment::with_heap(&heap));
        share(&heap, &relay, "count", &library, "count");
        share(&heap, &relay, "c:count", &library, "count");
        let (plain_at, plain) = relay.early_link(&heap, "count").unwrap();
        let (prefixed_at, prefixed) = relay.early_link(&heap, "c:count").unwrap();
        assert_eq!(plain_at, prefixed_at, "one location");
        assert_ne!(plain, prefixed, "two records");
        assert_eq!(plain.record(), relay.local_record("count").unwrap());
        assert_eq!(prefixed.record(), relay.local_record("c:count").unwrap());

        let program = Rc::new(Environment::with_heap(&heap));
        share(&heap, &program, "count", &relay, "count");
        share(&heap, &program, "c:count", &relay, "c:count");
        assert!(program.imports_location(&heap, "count", &plain_at));
        assert!(program.imports_location(&heap, "c:count", &prefixed_at));
        library.set(&heap, "count", n(9)).unwrap();
        let h = heap.borrow();
        assert_eq!(
            (plain.value(&h), prefixed.value(&h)),
            (Some(n(9)), Some(n(9)))
        );
    }

    /// One name links one record across calls, which are across forms: its
    /// slot's, which nothing replaces.
    #[test]
    fn one_name_links_one_record_however_often_it_is_asked_for() {
        let heap = new_shared_heap();
        let (library, program) = library_and_program(&heap);
        let first = library.early_link(&heap, "count").unwrap();
        assert_eq!(library.early_link(&heap, "count").unwrap(), first);
        assert_eq!(first.1.record(), library.local_record("count").unwrap());
        // Through the program's import, its own record over the same cell.
        let imported = program.early_link(&heap, "count").unwrap();
        assert_eq!(imported.0, first.0);
        assert_eq!(imported.1.record(), program.local_record("count").unwrap());
    }

    /// The link names the macro environment's record, not the use site's:
    /// a definition over the import at the use site leaves it reading,
    /// writing and locating the library's cell. A link to the use site's
    /// record would follow the definition.
    #[test]
    fn an_early_link_outlives_a_definition_over_the_import() {
        let heap = new_shared_heap();
        let (library, program) = library_and_program(&heap);
        let (location, link) = library.early_link(&heap, "count").unwrap();
        program.define(&heap, "count", n(100));
        library.set(&heap, "count", n(1)).unwrap();
        assert_eq!(link.value(&heap.borrow()), Some(n(1)));
        assert_eq!(program.get(&heap, "count"), Some(n(100)));
        assert_eq!(
            Some(link.record().cell(&heap.borrow()).location()),
            library.binding_location(&heap, "count")
        );
        assert_eq!(Some(location), library.binding_location(&heap, "count"));
    }

    /// E1's one deviation from the alias it replaces, deliberate (§2.3):
    /// the link is the macro environment's record, so a later re-point of
    /// that record — a definition there over its import, or an import over
    /// its definition — is followed. No program reaches it: a library's
    /// namespace binds nothing after its load.
    #[test]
    fn an_early_link_follows_a_repoint_of_the_definition_namespaces_record() {
        let heap = new_shared_heap();
        let (library, relay) = library_and_program(&heap);
        let (_, link) = relay.early_link(&heap, "count").unwrap();
        assert_eq!(link.value(&heap.borrow()), Some(n(0)));
        relay.define(&heap, "count", n(5));
        assert_eq!(
            link.value(&heap.borrow()),
            Some(n(5)),
            "a definition re-points the record the link names"
        );
        let other = Rc::new(Environment::with_heap(&heap));
        other.define(&heap, "count", n(7));
        share(&heap, &relay, "count", &other, "count");
        assert_eq!(
            link.value(&heap.borrow()),
            Some(n(7)),
            "and so does an import"
        );
        assert_eq!(
            library.get(&heap, "count"),
            Some(n(0)),
            "the old cell is left"
        );
    }

    /// Where the walk ends at a frame's import, which has no record, the
    /// link is a fresh record over the import's cell: in no slot, counted
    /// nowhere, reading the exporter's binding. A frame's own binding, and a
    /// name bound nowhere, link nothing.
    #[test]
    fn an_early_link_through_a_frames_import_is_a_fresh_record_over_its_cell() {
        let heap = new_shared_heap();
        let (library, program) = library_and_program(&heap);
        let frame = Rc::new(Environment::child_frame(Rc::clone(&program)));
        let cell = library.cell_of(&heap, "count").unwrap();
        frame.import_cell(&heap, "imported", cell);
        frame.define(&heap, "local", n(3));
        let counts = |heap: &Heap| (heap.binding_records(), heap.cells());
        let before = counts(&heap.borrow());

        let (location, link) = frame.early_link(&heap, "imported").unwrap();
        assert_eq!(location, cell.location());
        assert_eq!(Some(location), library.binding_location(&heap, "count"));
        assert_eq!(
            link.record().cell(&heap.borrow()),
            cell,
            "over the import's cell"
        );
        assert_ne!(Some(link.record()), library.local_record("count"));
        assert_ne!(Some(link.record()), program.local_record("count"));
        assert_eq!(counts(&heap.borrow()), before, "counted nowhere");
        library.set(&heap, "count", n(4)).unwrap();
        assert_eq!(link.value(&heap.borrow()), Some(n(4)));

        assert_eq!(frame.early_link(&heap, "local"), None, "a frame's own");
        assert_eq!(frame.early_link(&heap, "missing"), None);
        // The walk goes on to the namespace, whose slot's record it links.
        let (_, through) = frame.early_link(&heap, "count").unwrap();
        assert_eq!(Some(through.record()), program.local_record("count"));
    }
}

/// A relinked mention's link (#837's second PR): the record
/// [`Environment::relink_record`] answers for each kind of target, one
/// case per arm, and `None` where a target has no record. Every record it
/// answers is of a kind a link may name, which a pinned entry of a link
/// table holds it to in a check build.
#[cfg(test)]
mod relink_link_tests {
    use super::*;
    use crate::compiled_macro::CompiledMacro;
    use crate::heap::new_shared_heap;
    use crate::link_table::LinkTable;
    use crate::scope::{ScopeId, ScopeSet};
    use std::collections::{HashMap, HashSet};

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    fn scopes(ids: &[usize]) -> ScopeSet {
        ScopeSet::from_iter(ids.iter().map(|&id| ScopeId(id)))
    }

    /// The record code compiled in `namespace` links for `name`.
    fn linked(heap: &SharedHeap, namespace: &Environment, name: &str) -> Option<Record> {
        namespace.link_record(heap, name)
    }

    /// A fresh macro value, named `name`.
    fn a_macro(heap: &SharedHeap, name: &str) -> TaggedValue {
        let compiled = CompiledMacro {
            name: Rc::from(name),
            rules: vec![],
            max_pvars: 0,
            definition_scopes: ScopeSet::new(),
            template_symbols: HashSet::new(),
            inherited_identifiers: HashMap::new(),
            definition_env: None,
            foreign_expansions: vec![],
        };
        heap.borrow_mut().alloc_macro(Rc::new(compiled), vec![])
    }

    /// `link` is a record a link may name: not a placeholder, a
    /// read-through record or the by-name record. Asked of the record in
    /// every build, and of a link table pinned to it, whose `link_in`
    /// refuses any of the three in a check build
    /// (`LinkTable::check_pinned`).
    fn assert_pinnable(heap: &SharedHeap, link: BindingLink) {
        assert_eq!(link.record().refused_as_a_link(&heap.borrow()), None);
        let table = LinkTable::with_links(Box::new([Rc::from("pinned")]), &[Some(link)]);
        table.link_in(heap, &Rc::new(Environment::with_heap(heap)));
        assert!(table.is_pinned(0));
        assert_eq!(table.get(&heap.borrow(), 0), link.value(&heap.borrow()));
    }

    /// `relink_record(name, ByName)`, as a record that passed
    /// [`assert_pinnable`].
    fn by_name(heap: &SharedHeap, env: &Environment, name: &str) -> Option<BindingLink> {
        let link = env.relink_record(heap, name, RelinkTarget::ByName)?;
        assert_pinnable(heap, link);
        Some(link)
    }

    /// The location of the cell `link`'s record names.
    fn location(heap: &SharedHeap, link: BindingLink) -> BindingLocation {
        link.record().cell(&heap.borrow()).location()
    }

    /// A namespace's own binding: its slot's record, the same one however
    /// often it is asked for, so what the library assigns the link reads;
    /// and three targets are three records.
    #[test]
    fn a_namespaces_slot_links_its_record() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "helper", n(1));
        library.define(&heap, "other", n(2));
        let elsewhere = Rc::new(Environment::with_heap(&heap));
        elsewhere.define(&heap, "helper", n(3));

        let helper = by_name(&heap, &library, "helper").unwrap();
        assert_eq!(helper.record(), library.local_record("helper").unwrap());
        for _ in 0..10 {
            assert_eq!(by_name(&heap, &library, "helper"), Some(helper));
        }
        let other = by_name(&heap, &library, "other").unwrap();
        let third = by_name(&heap, &elsewhere, "helper").unwrap();
        assert!(helper != other && helper != third && other != third);

        library.set(&heap, "helper", n(10)).unwrap();
        assert_eq!(helper.value(&heap.borrow()), Some(n(10)));
        assert_eq!(third.value(&heap.borrow()), Some(n(3)));
        assert_eq!(by_name(&heap, &library, "missing"), None);
    }

    /// An import: the importing namespace's own record over the
    /// exporter's cell, one location under two records.
    #[test]
    fn an_import_links_the_importers_record_over_the_exporters_cell() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "count", n(0));
        let relay = Rc::new(Environment::with_heap(&heap));
        share(&heap, &relay, "count", &library, "count");

        let link = by_name(&heap, &relay, "count").unwrap();
        assert_eq!(link.record(), relay.local_record("count").unwrap());
        assert_ne!(link.record(), library.local_record("count").unwrap());
        assert_eq!(
            Some(location(&heap, link)),
            library.binding_location(&heap, "count")
        );
        library.set(&heap, "count", n(4)).unwrap();
        assert_eq!(link.value(&heap.borrow()), Some(n(4)));
    }

    /// A definition over the definition environment's own import re-points
    /// the slot's record in place, and the link follows it: no departure
    /// from a read by name.
    #[test]
    fn a_relink_follows_a_definition_over_the_import() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "count", n(0));
        let relay = Rc::new(Environment::with_heap(&heap));
        share(&heap, &relay, "count", &library, "count");
        let link = by_name(&heap, &relay, "count").unwrap();
        relay.define(&heap, "count", n(5));
        assert_eq!(link.value(&heap.borrow()), Some(n(5)));
        assert_eq!(relay.get(&heap, "count"), Some(n(5)));
        assert_eq!(library.get(&heap, "count"), Some(n(0)));
        assert_eq!(by_name(&heap, &relay, "count"), Some(link));
    }

    /// A name a host namespace reaches through its parent links the
    /// parent's record (E1). Once the host defines the name, the next ask
    /// links the host's own record, and the earlier link still reads the
    /// parent's: a target that travels with the syntax is not re-read by
    /// name.
    #[test]
    fn a_name_reached_through_a_parent_links_the_parents_record() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        let inherited = a_macro(&heap, "kw");
        global.define(&heap, "kw", inherited);
        let host = Rc::new(Environment::host_namespace(Rc::clone(&global)));

        let before = by_name(&heap, &host, "kw").unwrap();
        assert_eq!(before.record(), global.local_record("kw").unwrap());
        assert_eq!(before.value(&heap.borrow()), Some(inherited));

        let own = a_macro(&heap, "kw");
        host.define(&heap, "kw", own);
        let after = by_name(&heap, &host, "kw").unwrap();
        assert_eq!(after.record(), host.local_record("kw").unwrap());
        assert_eq!(after.value(&heap.borrow()), Some(own));
        assert_eq!(
            before.value(&heap.borrow()),
            Some(inherited),
            "the earlier link is the parent's record still"
        );
    }

    /// A namespace's name-visible scoped definition with no slot of the
    /// name is what the name alone reaches, so a relink by name links its
    /// entry's record; and a slot defined for the name afterwards is a
    /// nearer binding, which `get` then reads and the earlier link does not
    /// (the owner's ruling E1: the record the walk finds when it is asked).
    /// The next ask links the slot's. No program makes the shape: on a VM
    /// heap only the raw `define_scoped_definition` does, and the
    /// tree-walker's `Define` step makes one in a run-time frame, which is
    /// no macro's definition environment.
    #[test]
    fn a_visible_scoped_definition_links_its_entry_until_a_slot_is_defined() {
        let heap = new_shared_heap();
        let namespace = Rc::new(Environment::with_heap(&heap));
        namespace.define_scoped_definition(&heap, Rc::from("x"), scopes(&[1]), n(1));
        assert_eq!(namespace.get(&heap, "x"), Some(n(1)));
        assert!(namespace.local_record("x").is_none(), "no slot of the name");

        let entry = by_name(&heap, &namespace, "x").unwrap();
        assert_eq!(entry.value(&heap.borrow()), Some(n(1)));

        namespace.define(&heap, "x", n(2));
        assert_eq!(
            namespace.get(&heap, "x"),
            Some(n(2)),
            "the name reads the slot"
        );
        assert_eq!(
            entry.value(&heap.borrow()),
            Some(n(1)),
            "the earlier link is the scoped entry's record still"
        );
        let slot = by_name(&heap, &namespace, "x").unwrap();
        assert_eq!(slot.record(), namespace.local_record("x").unwrap());
        assert_ne!(slot, entry);
        assert_eq!(slot.value(&heap.borrow()), Some(n(2)));
    }

    /// A frame's import has no record: the link is a fresh one over the
    /// import's cell at each ask, in no slot and counted nowhere, reading
    /// and locating the exporter's binding.
    #[test]
    fn a_frames_import_links_a_fresh_record_over_its_cell() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "count", n(0));
        let program = Rc::new(Environment::with_heap(&heap));
        let frame = Rc::new(Environment::child_frame(Rc::clone(&program)));
        let cell = library.cell_of(&heap, "count").unwrap();
        frame.import_cell(&heap, "imported", cell);
        let counts = |heap: &Heap| (heap.binding_records(), heap.cells());
        let before = counts(&heap.borrow());

        let first = by_name(&heap, &frame, "imported").unwrap();
        let second = by_name(&heap, &frame, "imported").unwrap();
        assert_ne!(first, second, "a fresh record at each ask");
        for link in [first, second] {
            assert_eq!(location(&heap, link), cell.location());
            assert_ne!(link.record(), library.local_record("count").unwrap());
        }
        assert_eq!(counts(&heap.borrow()), before, "counted nowhere");
        library.set(&heap, "count", n(8)).unwrap();
        assert_eq!(first.value(&heap.borrow()), Some(n(8)));
        assert_eq!(second.value(&heap.borrow()), Some(n(8)));
    }

    /// A frame's keyword, by name: a snapshot record, a fresh record over
    /// a fresh free cell holding the macro, or the core-syntax marker,
    /// read now. A frame's variable links nothing, since a frame's place
    /// outlives no form.
    #[test]
    fn a_frames_keyword_by_name_links_a_snapshot_and_its_variable_nothing() {
        let heap = new_shared_heap();
        let program = Rc::new(Environment::with_heap(&heap));
        let frame = Rc::new(Environment::child_frame(Rc::clone(&program)));
        let keyword = a_macro(&heap, "kw");
        let marker = heap
            .borrow_mut()
            .core_syntax(crate::core_syntax::CoreForm::If);
        frame.define(&heap, "kw", keyword);
        frame.define(&heap, "my-if", marker);
        frame.define(&heap, "variable", n(3));
        let inner = Rc::new(Environment::child_frame(Rc::clone(&frame)));
        let counts = |heap: &Heap| (heap.binding_records(), heap.cells());
        let before = counts(&heap.borrow());

        // From the frame, and from a frame under it, whose walk finds it.
        for env in [&frame, &inner] {
            let first = by_name(&heap, env, "kw").unwrap();
            let second = by_name(&heap, env, "kw").unwrap();
            assert_ne!(first, second, "a fresh record at each ask");
            assert_ne!(
                location(&heap, first),
                location(&heap, second),
                "and a fresh cell"
            );
            assert_eq!(first.value(&heap.borrow()), Some(keyword));
            assert_eq!(
                by_name(&heap, env, "my-if").unwrap().value(&heap.borrow()),
                Some(marker)
            );
            assert_eq!(
                by_name(&heap, env, "variable"),
                None,
                "a frame's own variable has no record"
            );
        }
        assert_eq!(counts(&heap.borrow()), before, "counted nowhere");
    }

    /// A keyword at scopes. In a namespace's own table: the record of the
    /// entry at exactly those scopes, which a redefinition there stores
    /// into and another entry of the spelling, or a plain binding of it,
    /// leaves alone. In a frame's (a splice's or a `let-syntax`'s): a
    /// snapshot record of the keyword. Scopes nobody holds, and a frame's
    /// scoped variable, link nothing.
    #[test]
    fn a_scoped_keyword_links_its_entrys_record_or_a_frames_snapshot() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        let (identity, other) = (scopes(&[1]), scopes(&[2]));
        let first = a_macro(&heap, "kw");
        library.define_with_scopes(&heap, "kw", identity.clone(), first);
        library.define_with_scopes(&heap, "kw", other.clone(), a_macro(&heap, "kw"));
        library.define(&heap, "kw", a_macro(&heap, "kw"));
        let keyword = |env: &Environment, at: &ScopeSet| {
            let link = env.relink_record(&heap, "kw", RelinkTarget::ScopedKeyword(at))?;
            assert_pinnable(&heap, link);
            Some(link)
        };

        let link = keyword(&library, &identity).unwrap();
        assert_eq!(link.value(&heap.borrow()), Some(first));
        assert_eq!(
            Some(location(&heap, link)),
            library.scoped_definition_location(&heap, "kw", &identity)
        );
        assert_eq!(keyword(&library, &identity), Some(link), "one record");
        assert_ne!(keyword(&library, &other), Some(link));
        assert_ne!(link.record(), library.local_record("kw").unwrap());
        let second = a_macro(&heap, "kw");
        library.define_with_scopes(&heap, "kw", identity.clone(), second);
        assert_eq!(link.value(&heap.borrow()), Some(second), "a redefinition");
        assert_eq!(
            keyword(&library, &scopes(&[9])),
            None,
            "scopes nobody holds"
        );
        assert_eq!(
            keyword(&library, &scopes(&[1, 2])),
            None,
            "an identity, matched exactly"
        );

        let frame = Rc::new(Environment::child_frame(Rc::clone(&library)));
        let local = a_macro(&heap, "kw");
        frame.define_with_scopes(&heap, "kw", scopes(&[5]), local);
        frame.define_with_scopes(&heap, "variable", scopes(&[5]), n(3));
        let snapshot = keyword(&frame, &scopes(&[5])).unwrap();
        assert_eq!(snapshot.value(&heap.borrow()), Some(local));
        assert_ne!(keyword(&frame, &scopes(&[5])), Some(snapshot), "fresh");
        assert_eq!(
            keyword(&frame, &identity),
            None,
            "asked of the environment that holds the entry, not walked for"
        );
        assert_eq!(
            frame.relink_record(
                &heap,
                "variable",
                RelinkTarget::ScopedKeyword(&scopes(&[5]))
            ),
            None,
            "a frame's scoped variable has no record"
        );
    }

    /// Through a context: `Cx::relink_link` brands the record and says
    /// relinking found it, the pool keeps that in the `Link`, and
    /// `Cx::linkable` brands a pooled link again with its kind, for
    /// `Cx::linked_value` and `Cx::linked_location` to read what the
    /// record holds and where its cell is, which is where the binding is
    /// by name. An early link of the same binding is the same record, of
    /// the other kind. The context asks for the target it is given: the
    /// spelling's keyword at scopes, and a definition a macro introduced
    /// as each backend holds it, are records of their own.
    #[test]
    fn a_context_brands_a_relink_and_reads_a_pooled_one_back() {
        use crate::literal_pool::{LinkKind, LiteralPool};
        use crate::namespace_view::NamespaceView;

        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "helper", n(1));
        // The spelling as three other targets, each a record of its own: a
        // keyword at scopes, which is also the entry a tree-walker's
        // introduced definition is, and the VM's renamed global.
        let identity = scopes(&[1]);
        let keyword = a_macro(&heap, "helper");
        library.define_with_scopes(&heap, "helper", identity.clone(), keyword);
        library.define(&heap, "helper.g1", n(7));
        let pool = LiteralPool::new(&heap.borrow());
        crate::NoGcScope::with_cx(&heap, |cx| {
            let ns = NamespaceView::of(&library);
            let found = cx
                .relink_link(ns, "helper", RelinkTarget::ByName)
                .expect("the library binds it");
            assert_eq!(found.kind(), LinkKind::Relinked);
            assert_eq!(
                found.link().record(),
                library.local_record("helper").unwrap()
            );
            let link = pool.add_link(found);
            assert_eq!(link.kind(), LinkKind::Relinked);

            let again = cx.linkable(&pool, link);
            assert_eq!(again.kind(), LinkKind::Relinked);
            assert_eq!(again.link(), found.link());
            assert_eq!(cx.linked_value(again).map(|v| v.tagged()), Some(n(1)));
            assert_eq!(
                Some(cx.linked_location(again)),
                cx.binding_location(ns, "helper")
            );

            let (at, early) = cx.early_link(ns, "helper").unwrap();
            let early = cx.linkable(&pool, pool.add_link(early));
            assert_eq!(early.kind(), LinkKind::Early);
            assert_eq!(early.link(), found.link(), "one record, two kinds");
            assert_eq!(cx.linked_location(early), at);

            assert!(
                cx.relink_link(ns, "missing", RelinkTarget::ByName)
                    .is_none()
            );

            // The context asks for the target it was given, never for the
            // name alone.
            let scoped = IntroducedDefinition::Scoped(identity.clone());
            let renamed = IntroducedDefinition::Renamed("helper.g1".into());
            for (target, holds) in [
                (RelinkTarget::ScopedKeyword(&identity), keyword),
                (RelinkTarget::Introduced(&scoped), keyword),
                (RelinkTarget::Introduced(&renamed), n(7)),
            ] {
                let other = cx.relink_link(ns, "helper", target).expect("a record");
                assert_eq!(other.kind(), LinkKind::Relinked, "{target:?}");
                assert_ne!(other.link(), found.link(), "{target:?}");
                assert_eq!(
                    cx.linked_value(other).map(|v| v.tagged()),
                    Some(holds),
                    "{target:?}"
                );
            }
        });
        library.set(&heap, "helper", n(2)).unwrap();
        assert_eq!(pool.len(), 2);
    }

    /// A relink is asked with the environment's own heap: a debug build
    /// refuses another's, in the arms that answer a record without
    /// borrowing the heap too, where nothing else would notice and a
    /// context would brand a record of another heap.
    #[test]
    #[cfg_attr(not(debug_assertions), ignore = "needs a debug build")]
    #[should_panic(expected = "a namespace step with another heap's borrow")]
    fn a_relink_is_asked_with_the_environments_own_heap() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "helper", n(1));
        let other = new_shared_heap();
        library.relink_record(&other, "helper", RelinkTarget::ByName);
    }

    /// `Cx::linked_value` answers nothing for a record whose cell holds
    /// `UNBOUND`. No record `Cx::relink_link` answers is one, so the
    /// record is built by hand, over a free cell.
    #[test]
    fn a_link_over_an_unbound_cell_reads_no_value() {
        use crate::literal_pool::LinkKind;

        let heap = new_shared_heap();
        let record = {
            let mut heap = heap.borrow_mut();
            let cell = BindingCell::free(&mut heap, TaggedValue::UNBOUND);
            Record::new(&mut heap, cell)
        };
        crate::NoGcScope::with_cx(&heap, |cx| {
            let link = crate::Linkable::new(BindingLink::new(record), LinkKind::Relinked);
            assert!(cx.linked_value(link).is_none());
        });
    }

    /// `Cx::linkable` reads a link through the pool that made it and no
    /// other, in every build, as `LiteralPool::link` does.
    #[test]
    #[should_panic(expected = "a link read through another compilation's pool")]
    fn a_context_reads_a_link_through_its_own_pool_only() {
        use crate::literal_pool::LiteralPool;
        use crate::namespace_view::NamespaceView;

        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "helper", n(1));
        let (pool, other) = (
            LiteralPool::new(&heap.borrow()),
            LiteralPool::new(&heap.borrow()),
        );
        crate::NoGcScope::with_cx(&heap, |cx| {
            let found = cx
                .relink_link(NamespaceView::of(&library), "helper", RelinkTarget::ByName)
                .expect("the library binds it");
            let link = pool.add_link(found);
            cx.linkable(&other, link);
        });
    }

    /// The VM's introduced definition is a global of its own, renamed: the
    /// link is that global's slot record, and never the bare spelling's,
    /// which the library binds to something else here. Until its `Define`
    /// has run there is no slot and no record; `introduced_definition`
    /// does not answer one that is recorded but not yet bound either
    /// (`collect_introduced_globals`), so only a target built by hand
    /// reaches that `None`.
    #[test]
    fn the_vms_renamed_global_links_its_record_once_defined() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "count", n(100));
        library.define_introduced_global("count".into(), scopes(&[1]), "count.g1".into());
        let found = IntroducedDefinition::Renamed("count.g1".into());
        let introduced = || library.relink_record(&heap, "count", RelinkTarget::Introduced(&found));

        assert_eq!(
            library.introduced_definition(&heap, "count", &scopes(&[1, 7])),
            None,
            "recorded, not yet bound: no candidate"
        );
        assert_eq!(introduced(), None, "its `Define` has not run");
        library.define(&heap, "count.g1", n(10));
        assert_eq!(
            library.introduced_definition(&heap, "count", &scopes(&[1, 7])),
            Some(found.clone())
        );
        let link = introduced().unwrap();
        assert_pinnable(&heap, link);
        // Its record is beside its identity and in no slot (5c.9), the one
        // code that names the global links.
        assert_eq!(library.local_record("count.g1"), None);
        assert_eq!(Some(link.record()), linked(&heap, &library, "count.g1"));
        assert_ne!(link.record(), library.local_record("count").unwrap());
        assert_eq!(link.value(&heap.borrow()), Some(n(10)));
        // Defined again, it is the same record.
        library.define(&heap, "count.g1", n(11));
        assert_eq!(introduced(), Some(link));
        assert_eq!(link.value(&heap.borrow()), Some(n(11)));
        // A frame under the library holds no global.
        let frame = Environment::child_frame(Rc::clone(&library));
        assert_eq!(
            frame.relink_record(&heap, "count", RelinkTarget::Introduced(&found)),
            None
        );
    }

    /// The tree-walker's introduced definition is a scoped entry: the link
    /// is the record of the entry at exactly the chosen scopes, among two
    /// runs' entries and a plain binding of the spelling. An identity the
    /// library does not hold links nothing: never the spelling's record.
    /// Nor does a raw frame root's entry, a variable's or a keyword's.
    #[test]
    fn the_tree_walkers_scoped_entry_links_its_record_never_the_spellings() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "count", n(100));
        library.define_with_scopes(&heap, "count", scopes(&[1]), n(10));
        library.define_with_scopes(&heap, "count", scopes(&[2]), n(20));
        let introduced = |at: &ScopeSet| {
            let found = IntroducedDefinition::Scoped(at.clone());
            let link = library.relink_record(&heap, "count", RelinkTarget::Introduced(&found))?;
            assert_pinnable(&heap, link);
            Some(link)
        };

        for (mention, run, value) in [(scopes(&[1, 7]), 1, 10), (scopes(&[2, 8]), 2, 20)] {
            let found = library
                .introduced_definition(&heap, "count", &mention)
                .unwrap();
            assert_eq!(found, IntroducedDefinition::Scoped(scopes(&[run])));
            let link = library
                .relink_record(&heap, "count", RelinkTarget::Introduced(&found))
                .unwrap();
            assert_eq!(Some(link), introduced(&scopes(&[run])));
            assert_eq!(link.value(&heap.borrow()), Some(n(value)));
            assert_eq!(
                Some(location(&heap, link)),
                library.scoped_definition_location(&heap, "count", &scopes(&[run]))
            );
            assert_ne!(link.record(), library.local_record("count").unwrap());
        }
        assert_ne!(introduced(&scopes(&[1])), introduced(&scopes(&[2])));
        assert_eq!(introduced(&scopes(&[9])), None, "an identity nobody holds");
        assert_eq!(library.get(&heap, "count"), Some(n(100)));

        // A raw frame root's scoped definition is not linked.
        let frame = Environment::child_frame(Rc::clone(&library));
        frame.define_with_scopes(&heap, "count", scopes(&[3]), n(30));
        let found = IntroducedDefinition::Scoped(scopes(&[3]));
        assert_eq!(
            frame.relink_record(&heap, "count", RelinkTarget::Introduced(&found)),
            None
        );
        // Nor a keyword it holds there, which a `ScopedKeyword` target
        // links by a snapshot.
        frame.define_with_scopes(&heap, "kw", scopes(&[4]), a_macro(&heap, "kw"));
        let found = IntroducedDefinition::Scoped(scopes(&[4]));
        assert!(
            frame
                .relink_record(&heap, "kw", RelinkTarget::ScopedKeyword(&scopes(&[4])))
                .is_some()
        );
        assert_eq!(
            frame.relink_record(&heap, "kw", RelinkTarget::Introduced(&found)),
            None
        );
    }
}

/// A relinked mention can name a *binding* a macro introduced, not only a
/// spelling (#408). `hygiene_matrix.rs`'s `introducing` rows say it from
/// Scheme; these pin how each backend's storage is found and what is
/// refused.
#[cfg(test)]
mod introduced_definition_tests {
    use super::*;
    use crate::heap::new_shared_heap;

    fn scopes(ids: &[usize]) -> ScopeSet {
        let mut set = ScopeSet::new();
        for id in ids {
            set.add_scope(crate::scope::ScopeId(*id));
        }
        set
    }

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    /// A library as the tree-walker leaves it after a definer ran twice beside
    /// a plain definition of the same spelling.
    fn tree_walker_library(heap: &SharedHeap) -> Rc<Environment> {
        let library = Rc::new(Environment::with_heap(heap));
        library.define(heap, "count", n(100));
        library.define_with_scopes(heap, "count", scopes(&[1]), n(10));
        library.define_with_scopes(heap, "count", scopes(&[2]), n(20));
        library
    }

    #[test]
    fn a_mentions_scopes_select_its_own_generators_definition() {
        let heap = new_shared_heap();
        let library = tree_walker_library(&heap);
        // A use of the generated macro adds its own expansion scope.
        for (mention, run) in [(scopes(&[1, 7]), 1), (scopes(&[2, 8]), 2)] {
            let found = library
                .introduced_definition(&heap, "count", &mention)
                .unwrap();
            assert_eq!(found, IntroducedDefinition::Scoped(scopes(&[run])));
        }
        // No scopes select the plain one, which is not an introduced
        // definition; nor is a spelling the library does not have.
        assert!(
            library
                .introduced_definition(&heap, "count", &scopes(&[9]))
                .is_none()
        );
        assert!(
            library
                .introduced_definition(&heap, "other", &scopes(&[1]))
                .is_none()
        );
        assert!(library.has_introduced_definition("count"));
        assert!(!library.has_introduced_definition("other"));
    }

    /// The record a relinked mention of a definition the tree-walker
    /// introduced links (`RelinkTarget::Introduced`, #837): reading,
    /// assigning and locating that definition, and nothing else of the
    /// spelling.
    #[test]
    fn a_scoped_relink_reads_writes_and_locates_that_definition() {
        let heap = new_shared_heap();
        let library = tree_walker_library(&heap);
        let program = Rc::new(Environment::with_heap(&heap));
        program.define(&heap, "count", n(-1));
        let link = |run: usize| {
            let found = IntroducedDefinition::Scoped(scopes(&[run]));
            library
                .relink_record(&heap, "count", RelinkTarget::Introduced(&found))
                .expect("the library holds that identity")
        };
        let (first, second) = (link(1), link(2));

        assert_eq!(first.value(&heap.borrow()), Some(n(10)));
        assert_eq!(second.value(&heap.borrow()), Some(n(20)));

        assert!(first.assign(&mut heap.borrow_mut(), n(11)));
        assert_eq!(first.value(&heap.borrow()), Some(n(11)));
        assert_eq!(
            library.scoped_definition_value(&heap, "count", &scopes(&[1])),
            Some(n(11))
        );
        // Nothing else of the spelling moved: not the second run's, not the
        // library's plain one, not the program's.
        assert_eq!(second.value(&heap.borrow()), Some(n(20)));
        assert_eq!(library.get(&heap, "count"), Some(n(100)));
        assert_eq!(program.get(&heap, "count"), Some(n(-1)));

        let located = |link: BindingLink| Some(link.record().cell(&heap.borrow()).location());
        assert!(matches!(located(first), Some(BindingLocation::Cell(..))));
        assert_ne!(located(first), located(second));
        assert_ne!(located(first), library.binding_location(&heap, "count"));
    }

    /// The scopes are an identity, matched exactly. Resolved as a
    /// *reference* instead, an identity the library does not hold would
    /// fall back by name and read — and assign — the plain `count`. An
    /// identity the library does not hold links nothing.
    #[test]
    fn an_identity_the_library_does_not_hold_links_nothing() {
        let heap = new_shared_heap();
        let library = tree_walker_library(&heap);
        let found = IntroducedDefinition::Scoped(scopes(&[9]));
        assert_eq!(
            library.relink_record(&heap, "count", RelinkTarget::Introduced(&found)),
            None
        );
        // Nor does a spelling it does not have at all.
        let found = IntroducedDefinition::Scoped(scopes(&[1]));
        assert_eq!(
            library.relink_record(&heap, "other", RelinkTarget::Introduced(&found)),
            None
        );
        assert_eq!(library.get(&heap, "count"), Some(n(100)));
    }

    #[test]
    fn the_vms_renamed_global_is_found_by_the_same_question() {
        let heap = new_shared_heap();
        // The VM renames an introduced definition to a global of its own and
        // records the identity, without exposing the bare name.
        let library = Rc::new(Environment::with_heap(&heap));
        for (run, renamed, value) in [(1, "count.g1", 10), (2, "count.g2", 20)] {
            library.define(&heap, renamed, n(value));
            library.define_introduced_global("count".into(), scopes(&[run]), renamed.into());
        }
        let found = library
            .introduced_definition(&heap, "count", &scopes(&[1, 7]))
            .unwrap();
        assert_eq!(found, IntroducedDefinition::Renamed("count.g1".into()));
        assert!(library.has_introduced_definition("count"));
    }

    #[test]
    fn a_lexical_binding_is_not_an_introduced_definition() {
        let heap = new_shared_heap();
        // A `let`-bound variable around the macro's definition is a scoped
        // binding in a *child* frame. It is not something a relinked mention
        // can name — it lives in a run-time frame — so it is left to scoped
        // resolution.
        let library = Rc::new(Environment::with_heap(&heap));
        let body = Rc::new(Environment::child_frame(Rc::clone(&library)));
        body.define_with_scopes(&heap, "f", scopes(&[3]), n(1));
        assert!(
            body.introduced_definition(&heap, "f", &scopes(&[3, 7]))
                .is_none()
        );
        assert!(!body.has_introduced_definition("f"));

        // From inside a body, the root's definitions are still found.
        library.define_scoped_definition(&heap, "g", scopes(&[4]), n(2));
        assert_eq!(
            body.introduced_definition(&heap, "g", &scopes(&[4, 7])),
            Some(IntroducedDefinition::Scoped(scopes(&[4])))
        );
    }
}

/// No read of a namespace answers a record or a cell (#834, critique D2): a
/// namespace's every binding is a record over a cell, and every path that
/// reads one dereferences it, whatever kind of binding it is. Each kind
/// holds a fixnum of its own, so an answer that is a record, a cell or
/// another binding's value fails by value.
#[cfg(test)]
mod record_read_tests {
    use super::*;
    use crate::NamespaceView;
    use crate::heap::new_shared_heap;
    use crate::library::Library;

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    fn scopes(ids: &[usize]) -> ScopeSet {
        let mut set = ScopeSet::new();
        for id in ids {
            set.add_scope(ScopeId(*id));
        }
        set
    }

    #[test]
    fn no_namespace_read_answers_a_record() {
        let heap = new_shared_heap();
        // Where the imports come from.
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "lib", n(2));
        library.define(&heap, "aliased-lib", n(8));
        let mut exporting = Library::with_env(vec!["t13".to_string()], Rc::clone(&library));
        exporting.export_value(&heap, "free".to_string(), n(9));

        let ns = Rc::new(Environment::with_heap(&heap));
        // Its own binding, and an import.
        ns.define(&heap, "own", n(1));
        share(&heap, &ns, "imported", &library, "lib");
        // A visible scoped definition, and an invisible one: the tree-walker's
        // introduced definition.
        ns.define_scoped_definition(&heap, "visible", scopes(&[3]), n(3));
        ns.define_with_scopes(&heap, "hidden", scopes(&[4]), n(4));
        // The VM's introduced definition: its identity recorded at compile
        // time, its renamed global defined when the code runs. A link names
        // its record; no read by name reaches it (5c.9).
        ns.define_introduced_global("renamed".into(), scopes(&[5]), "renamed #5".into());
        ns.define(&heap, "renamed #5", n(5));
        // One export imported under two names: two records over one cell
        // (GC_DESIGN §4.7), which until #837 the desugarer's import alias
        // also made.
        share(&heap, &ns, "aliased", &library, "aliased-lib");
        share(&heap, &ns, "aliased-too", &library, "aliased-lib");
        assert_ne!(ns.local_slot("aliased"), ns.local_slot("aliased-too"));
        assert_eq!(
            ns.cell_of(&heap, "aliased"),
            ns.cell_of(&heap, "aliased-too"),
            "two records, one cell"
        );
        // A free cell's export.
        assert!(exporting.import_into(&heap, &ns, "free", "free"));

        let by_name: Vec<(&str, i64)> = vec![
            ("own", 1),
            ("imported", 2),
            ("visible", 3),
            ("aliased", 8),
            ("aliased-too", 8),
            ("free", 9),
        ];
        let unscoped = ScopeSet::new();
        for &(name, value) in &by_name {
            let want = Some(n(value));
            assert_eq!(ns.get(&heap, name), want, "get {name}");
            assert_eq!(
                ns.get_with_scopes(&heap, name, &unscoped).unwrap(),
                want,
                "get_with_scopes {name}"
            );
            assert_eq!(
                ns.resolve_with_scopes(&heap, name, &unscoped).unwrap().0,
                want,
                "resolve_with_scopes {name}"
            );
            assert_eq!(
                NamespaceView::of(&ns).get(&heap, name),
                want,
                "NamespaceView::get {name}"
            );
            let (looked_up, resolved) = crate::NoGcScope::with_cx(&heap, |cx| {
                let looked_up = cx.lookup(&ns, name).map(|value| value.tagged());
                let resolved = cx
                    .resolve_with_scopes(&ns, name, &unscoped)
                    .unwrap()
                    .0
                    .map(|value| value.tagged());
                (looked_up, resolved)
            });
            assert_eq!(looked_up, want, "Cx::lookup {name}");
            assert_eq!(resolved, want, "Cx::resolve_with_scopes {name}");
        }

        // The scoped definitions, by their identities, and by a reference
        // that carries one more scope.
        for (name, identity, value) in [("visible", 3, 3), ("hidden", 4, 4)] {
            let want = Some(n(value));
            for reference in [scopes(&[identity]), scopes(&[identity, 40])] {
                assert_eq!(
                    ns.get_with_scopes(&heap, name, &reference).unwrap(),
                    want,
                    "get_with_scopes {name} {reference}"
                );
                assert_eq!(
                    ns.resolve_with_scopes(&heap, name, &reference).unwrap(),
                    (want, true),
                    "resolve_with_scopes {name} {reference}"
                );
                let resolved = crate::NoGcScope::with_cx(&heap, |cx| {
                    cx.resolve_with_scopes(&ns, name, &reference)
                        .unwrap()
                        .0
                        .map(|value| value.tagged())
                });
                assert_eq!(resolved, want, "Cx::resolve_with_scopes {name} {reference}");
            }
            assert_eq!(
                ns.scoped_definition_value(&heap, name, &scopes(&[identity])),
                want,
                "scoped_definition_value {name}"
            );
        }
        assert_eq!(ns.get(&heap, "hidden"), None, "not visible by name");

        // By slot, whose record is what a VM link table links (#836).
        for (name, value) in [
            ("own", 1),
            ("imported", 2),
            ("aliased", 8),
            ("aliased-too", 8),
            ("free", 9),
        ] {
            let slot = ns.local_slot(name).unwrap();
            let view = NamespaceView::of(&ns);
            assert_eq!(ns.slot_value(&heap, slot), n(value), "slot_value {name}");
            assert_eq!(
                ns.slot_value_in(&heap.borrow(), slot),
                n(value),
                "slot_value_in {name}"
            );
            assert_eq!(
                view.slot_value(&heap, slot),
                n(value),
                "NamespaceView::slot_value {name}"
            );
            assert_eq!(
                view.slot_value_in(&heap.borrow(), slot),
                n(value),
                "NamespaceView::slot_value_in {name}"
            );
        }

        // Enumerated, as an import set reads a library: every slot.
        let mut bindings = ns.bindings(&heap);
        bindings.sort_by(|a, b| a.0.cmp(&b.0));
        let expected: Vec<(String, TaggedValue)> = [
            ("aliased", 8),
            ("aliased-too", 8),
            ("free", 9),
            ("imported", 2),
            ("own", 1),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), n(value)))
        .collect();
        assert_eq!(bindings, expected);

        // The introduced definitions' records, the VM's and the
        // tree-walker's, each read through its cell.
        let renamed = ns.introduced_records(&heap, "renamed");
        assert_eq!(renamed.len(), 1, "{renamed:?}");
        assert_eq!(
            (&renamed[0].identity, renamed[0].scope, renamed[0].value),
            (&scopes(&[5]), Some(ScopeId(5)), n(5))
        );
        let hidden = ns.introduced_records(&heap, "hidden");
        assert_eq!(hidden.len(), 1, "{hidden:?}");
        assert_eq!(
            (&hidden[0].identity, hidden[0].scope, hidden[0].value),
            (&scopes(&[4]), Some(ScopeId(4)), n(4))
        );
        assert!(
            ns.introduced_records(&heap, "visible").is_empty(),
            "a visible definition is no introduced one"
        );

        // A library's export, read off its cell.
        assert_eq!(exporting.get_export_tagged(&heap, "free"), Some(n(9)));
        let exports: Vec<(String, TaggedValue)> = exporting
            .exports_iter_tagged(&heap)
            .map(|(name, value)| (name.clone(), value))
            .collect();
        assert_eq!(exports, [("free".to_string(), n(9))]);

        assert_eq!(ns.recount(&heap.borrow()), ns.counted());
    }
}

/// A namespace's charge on the heap's external bytes (#615): made, grown,
/// given back; and a frame's, which is nothing.
#[cfg(test)]
mod namespace_charge_tests {
    use super::*;
    use crate::heap::new_shared_heap;

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    /// The heap's external bytes less the host payload slab's own charge,
    /// which a specifier's entry grows (#992).
    fn external(heap: &SharedHeap) -> usize {
        let heap = heap.borrow();
        heap.external_bytes() - heap.host_payload_bytes()
    }

    #[test]
    fn a_namespace_charges_its_tables_as_they_grow_and_gives_them_back() {
        let heap = new_shared_heap();
        let env = Rc::new(Environment::with_heap(&heap));
        let made = external(&heap);
        // A fresh namespace is charged its `Rc` allocation, the environment
        // and its rare tables' box, and nothing else, every table being
        // empty: pinned exactly, so that a term `table_bytes` kept for a
        // field that has gone (the alias table's, #837) is seen.
        assert_eq!(
            made,
            RC_COUNTS + size_of::<Environment>() + size_of::<RareTables>()
        );
        assert_eq!(env.charged_bytes(), Some(made));

        for i in 0..1000 {
            env.define(&heap, format!("name-{i}"), n(i));
        }
        let grown = external(&heap);
        // A slot and a name apiece at the least; the index is on top.
        let least = 1000 * (size_of::<(Rc<str>, TaggedValue)>() + RC_COUNTS + "name-0".len());
        assert!(grown >= made + least, "{made} then {grown}");
        assert_eq!(env.charged_bytes(), Some(grown));

        // Redefining a name writes its slot in place: no table grows.
        for i in 0..1000 {
            env.define(&heap, format!("name-{i}"), n(-i));
        }
        assert_eq!(external(&heap), grown);

        drop(env);
        assert_eq!(external(&heap), 0);
    }

    /// The positive control of the give-up's `debug_assert`s (#992): a
    /// namespace that grows after its charge was given up panics in a debug
    /// build.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "grew (#992)")]
    fn a_namespace_that_grows_after_its_give_up_panics_in_debug() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        ns.give_up_namespace_charge();
        ns.define(&heap, "x", n(1));
    }

    /// Without the `debug_assert`s, a namespace that grows after its charge
    /// was given up changes nothing (#992): neither the heap's external
    /// bytes nor its sums, and its drop gives nothing back a second time.
    #[test]
    #[cfg(not(debug_assertions))]
    fn a_namespace_that_grows_after_its_give_up_changes_nothing_in_release() {
        let heap = new_shared_heap();
        let counts = || {
            let h = heap.borrow();
            (h.namespaces(), h.binding_records(), h.cells())
        };
        let ns = Rc::new(Environment::with_heap(&heap));
        ns.define(&heap, "x", n(1));
        ns.give_up_namespace_charge();
        assert_eq!(external(&heap), 0);
        assert_eq!(counts(), (0, 0, 0));
        for i in 0..100 {
            ns.define(&heap, format!("y-{i}"), n(i));
        }
        ns.set(&heap, "x", n(2)).unwrap();
        assert_eq!(external(&heap), 0);
        assert_eq!(counts(), (0, 0, 0));
        assert_eq!(ns.charged_bytes(), Some(0));
        drop(ns);
        assert_eq!(external(&heap), 0);
        assert_eq!(counts(), (0, 0, 0));
    }

    /// The heap counts a namespace while it lives, and its records and own
    /// cells with it (#834): made, +1; dropped, −1 and what it held. A frame
    /// is not a namespace, and its own bindings are not records.
    #[test]
    fn a_namespace_is_counted_while_it_lives() {
        let heap = new_shared_heap();
        let counts = || {
            let h = heap.borrow();
            (h.namespaces(), h.binding_records(), h.cells())
        };
        assert_eq!(counts(), (0, 0, 0));
        let ns = Rc::new(Environment::with_heap(&heap));
        assert_eq!(counts(), (1, 0, 0));
        let frame = Rc::new(Environment::child_frame(Rc::clone(&ns)));
        frame.define(&heap, "the frame's own", n(1));
        assert_eq!(counts(), (1, 0, 0), "a frame is counted nowhere");
        ns.define(&heap, "x", n(2));
        assert_eq!(counts(), (1, 1, 1));
        drop(frame);
        assert_eq!(counts(), (1, 1, 1));
        drop(ns);
        assert_eq!(counts(), (0, 0, 0));
    }

    /// A host namespace is counted while it lives, as a parentless one is
    /// (the owner's ruling (a) of 2026-11-07 on #835's question 2): made,
    /// +1; a define, a record and a cell; a read-through record, a record,
    /// its table charged; its adoption by a define, a cell; dropped, every
    /// count and its charge back where they started.
    #[test]
    fn a_host_namespace_is_counted_while_it_lives() {
        let heap = new_shared_heap();
        let counts = || {
            let h = heap.borrow();
            (h.namespaces(), h.binding_records(), h.cells())
        };
        let global = Rc::new(Environment::with_heap(&heap));
        global.define(&heap, "x", n(1));
        let (namespaces, records, cells) = counts();
        let start = external(&heap);

        let host = Rc::new(Environment::host_namespace(Rc::clone(&global)));
        assert_eq!(counts(), (namespaces + 1, records, cells));
        assert!(external(&heap) > start, "charged for its tables");
        host.define(&heap, "own", n(2));
        assert_eq!(counts(), (namespaces + 1, records + 1, cells + 1));

        let unlinked = host.charged_bytes().unwrap();
        let child = host.link_record(&heap, "x").unwrap();
        assert_eq!(counts(), (namespaces + 1, records + 2, cells + 1));
        assert!(
            host.charged_bytes().unwrap() >= unlinked + size_of::<RefCell<ReadThrough>>(),
            "the read-through table is charged"
        );
        assert_eq!(host.link_record(&heap, "x"), Some(child));
        assert_eq!(counts(), (namespaces + 1, records + 2, cells + 1));

        host.define(&heap, "x", n(3));
        assert_eq!(host.local_record("x"), Some(child), "adopted");
        assert_eq!(counts(), (namespaces + 1, records + 2, cells + 2));
        assert_eq!(host.recount(&heap.borrow()), host.counted());

        drop(host);
        assert_eq!(counts(), (namespaces, records, cells));
        assert_eq!(external(&heap), start);
    }

    /// A set of one scope, `id`: the identity of one expansion's definition.
    fn one_scope(id: usize) -> ScopeSet {
        let mut scopes = ScopeSet::new();
        scopes.add_scope(crate::scope::ScopeId(id));
        scopes
    }

    /// What an index of `positions` bindings, each filed under a key of its
    /// own, holds at the least, each buffer on its own: the heads map, a
    /// table of at least that capacity, and the previous vector, a link per
    /// position.
    fn least_index(positions: usize) -> usize {
        hash_table_bytes::<crate::scope::ScopeId, u32>(positions) + positions * size_of::<u32>()
    }

    /// The running sum of a namespace's spellings' buffers.
    fn entries(env: &Environment) -> usize {
        let charge = env.rare.get().and_then(|rare| rare.namespace.as_ref());
        charge.expect("a namespace with an account").entries.get()
    }

    /// The same, by a walk of every spelling, which the sum spares the
    /// recharges.
    fn walked(env: &Environment) -> usize {
        let lists: usize = env.scoped_bindings.borrow().values().map(list_bytes).sum();
        let Some(rare) = env.rare.get() else {
            return lists;
        };
        let indexes: usize = rare
            .scoped_index
            .borrow()
            .values()
            .map(ScopeIndex::buffer_bytes)
            .sum();
        let introduced: usize = rare.introduced_global_names.borrow().buffer_bytes();
        lists + indexes + introduced
    }

    /// The tree-walker binds a macro's introduced definition under the
    /// expansion's scopes, so each expansion of `hidden-define`'s macro adds
    /// one binding to the spelling's list, and a position to its index
    /// (#833). The namespace charges both as they grow, and gives them back.
    #[test]
    fn a_namespace_charges_a_spelling_s_scoped_list_and_its_index() {
        let heap = new_shared_heap();
        let env = Rc::new(Environment::with_heap(&heap));
        let made = external(&heap);
        for i in 0..1000 {
            env.define_scoped_definition(&heap, "state", one_scope(100 + i), n(i as i64));
        }
        let grown = external(&heap);
        let list = env.scoped_bindings.borrow()["state"].capacity() * size_of::<ScopedBinding>();
        assert!(list >= 1000 * size_of::<ScopedBinding>());
        let least = list + least_index(1000);
        assert!(
            grown >= made + least,
            "{made} then {grown}, at least {least} more"
        );
        assert_eq!(env.charged_bytes(), Some(grown));

        // Bound again at the same scopes, a binding is written in place.
        for i in 0..1000 {
            env.define_scoped_definition(&heap, "state", one_scope(100 + i), n(-(i as i64)));
        }
        assert_eq!(external(&heap), grown);

        drop(env);
        assert_eq!(external(&heap), 0);
    }

    /// The VM renames each expansion's definition to a fresh global and
    /// records its identity under the spelling (`Introduced`), indexed past
    /// `INDEX_ABOVE`. The namespace charges the identities and the index as
    /// they grow, and gives them back.
    #[test]
    fn a_namespace_charges_its_introduced_globals() {
        let heap = new_shared_heap();
        let env = Rc::new(Environment::with_heap(&heap));
        let made = external(&heap);
        let record = |i: usize, renamed: &str| {
            let renamed = Rc::from(format!("{renamed}.{i}"));
            env.define_introduced_global(Rc::from("state"), one_scope(100 + i), renamed);
        };
        for i in 0..1000 {
            record(i, "state");
        }
        let grown = external(&heap);
        let names: usize = (0..1000)
            .map(|i| RC_COUNTS + format!("state.{i}").len())
            .sum();
        let least = 1000 * size_of::<(ScopeSet, Rc<str>)>()
            + size_of::<ScopeIndex>()
            + least_index(1000)
            + names;
        assert!(
            grown >= made + least,
            "{made} then {grown}, at least {least} more"
        );
        assert_eq!(env.charged_bytes(), Some(grown));

        // Recorded again at the same scopes, under the name a compile of the
        // same expansion gives it, an identity is overwritten.
        for i in 0..1000 {
            record(i, "state");
        }
        assert_eq!(external(&heap), grown);

        drop(env);
        assert_eq!(external(&heap), 0);
    }

    /// The running sum is what a walk of the spellings finds, and the
    /// charge what the tables hold, after every write: spellings of one
    /// binding, whose list is inline, of a few, of one past the namespace's
    /// threshold, where the index is built, and of many, each bound by both
    /// scoped writers and recorded as introduced globals, with redefinitions
    /// between.
    #[test]
    fn the_running_sum_is_what_the_tables_hold() {
        let heap = new_shared_heap();
        let env = Rc::new(Environment::with_heap(&heap));
        assert_eq!(entries(&env), 0);
        let sizes = [1, 2, 5, INDEX_ABOVE, INDEX_ABOVE + 1, 40, 300];
        for (k, size) in sizes.into_iter().enumerate() {
            for i in 0..size {
                let scopes = one_scope(1000 * (k + 1) + i);
                let value = n(i as i64);
                env.define_with_scopes(&heap, format!("p{k}"), scopes.clone(), value);
                env.define_scoped_definition(&heap, format!("d{k}"), scopes.clone(), value);
                let renamed = Rc::from(format!("g{k}.{i}"));
                env.define_introduced_global(Rc::from(format!("g{k}")), scopes.clone(), renamed);
                if i % 3 == 0 {
                    env.define_with_scopes(&heap, format!("p{k}"), scopes.clone(), n(-1));
                    let renamed = Rc::from(format!("g{k}.{i}"));
                    env.define_introduced_global(Rc::from(format!("g{k}")), scopes, renamed);
                }
                assert_eq!(entries(&env), walked(&env), "spelling {k}, binding {i}");
                // And the charge settled it: what the tables hold now, a
                // spelling's list that grew alone among them. A renamed
                // global's name trails until a table next grows, as a slot's
                // does.
                let charge = env.rare.get().and_then(|rare| rare.namespace.as_ref());
                let now = env.table_bytes(charge.expect("an account"));
                let charged = env.charged_bytes().expect("an account");
                let name = RC_COUNTS + format!("g{k}.{i}").len();
                assert!(now - charged <= name, "spelling {k}, binding {i}");
                env.recharge();
                assert_eq!(env.charged_bytes(), Some(now), "spelling {k}, binding {i}");
            }
        }
        assert!(entries(&env) > 0);
        // A plain definition, and a scoped one at the empty set, which is
        // stored by name, grow no spelling's buffers.
        env.define(&heap, "plain", n(1));
        env.define_with_scopes(&heap, "bare", ScopeSet::new(), n(2));
        assert_eq!(entries(&env), walked(&env));
    }

    /// An `environment` is built by import: what it holds is its slots,
    /// their names and the index — each charged to the importer, none to
    /// the library. Each import's record is an object, charged in the live
    /// bytes and not here (#834).
    #[test]
    fn an_imported_binding_charges_the_importer() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        for i in 0..300 {
            library.define(&heap, format!("export-{i}"), n(i));
        }
        let library_charge = library.charged_bytes().unwrap();
        let importer = Rc::new(Environment::with_heap(&heap));
        let before = importer.charged_bytes().unwrap();
        for i in 0..300 {
            let name = format!("export-{i}");
            share(&heap, &importer, name.as_str(), &library, &name);
        }
        let after = importer.charged_bytes().unwrap();
        let least = 300 * size_of::<(Rc<str>, TaggedValue)>();
        assert!(after >= before + least, "{before} then {after}");
        assert_eq!(library.charged_bytes(), Some(library_charge));
        assert_eq!(external(&heap), library_charge + after);

        drop(importer);
        assert_eq!(external(&heap), library_charge);
    }

    /// The tree-walker builds a frame per call and per `let`-bound
    /// temporary; none of them is a namespace, whatever is bound in it.
    /// Read while each frame is alive, with every table it has grown: a
    /// frame that charged and gave the charge back when it dropped would
    /// leave the account where it started all the same.
    #[test]
    fn a_frame_charges_nothing() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        let start = external(&heap);
        let mut scopes = ScopeSet::new();
        scopes.add_scope(crate::scope::ScopeId(3));
        for depth in 0..100 {
            let frame = Rc::new(Environment::child_frame(Rc::clone(&global)));
            for i in 0..depth {
                frame.define(&heap, format!("v{i}"), n(i));
                frame.define_with_scopes(&heap, format!("s{i}"), scopes.clone(), n(i));
            }
            assert_eq!(frame.charged_bytes(), None);
            assert!(!frame.is_namespace());
            assert_eq!(external(&heap), start, "a frame of {depth}");
        }

        // A frame that grows a spelling's buffers: one spelling bound past a
        // frame's threshold, so that it is indexed. A frame sums none of
        // them (#833). (It was also recorded as introduced globals, as the
        // VM recorded them in a host's environment while that was a frame,
        // until #835; since #991's 4f.6b an introduced global in a frame is
        // refused in a debug build, as `frame_bytes` refused it already.)
        let frame = Rc::new(Environment::child_frame(Rc::clone(&global)));
        for k in 0..=FRAME_INDEX_ABOVE {
            let mut scopes = ScopeSet::new();
            scopes.add_scope(crate::scope::ScopeId(100 + k));
            frame.define_with_scopes(&heap, "deep", scopes.clone(), n(k as i64));
        }
        let rare = frame
            .rare
            .get()
            .expect("an indexed frame has the rare tables");
        assert!(rare.scoped_index.borrow().contains_key("deep"));
        assert!(frame.scoped_bindings.borrow()["deep"].spilled());
        assert_eq!(frame.charged_bytes(), None);
        assert_eq!(external(&heap), start, "a frame of one indexed spelling");
    }

    /// The kind is the constructor's (4b's start decision 4 on #782): the
    /// namespace constructors make parentless namespaces, the host
    /// namespace's makes a namespace whose parent is a parentless one
    /// (#835), and the frame constructors make frames, which have a parent.
    /// What answers to the kind answers as it did when it read the parent: a
    /// namespace of either kind charges its heap's account, which every
    /// parentless namespace has since #834. `frame_kind` names each frame
    /// and no namespace, as the VM's refusal reads it (#835).
    #[test]
    fn each_constructor_sets_its_kind() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        let in_hand = Rc::new(Environment::namespace(&heap.borrow()));
        for namespace in [&global, &in_hand] {
            assert_eq!(namespace.kind, Kind::Namespace);
            assert!(namespace.is_namespace() && !namespace.holds_temporaries());
            assert_eq!(namespace.frame_kind(), None);
            assert!(namespace.parent().is_none());
        }
        assert!(global.charged_bytes().is_some() && in_hand.charged_bytes().is_some());

        let frame = Environment::child_frame(Rc::clone(&global));
        assert_eq!(frame.kind, Kind::Frame);
        assert!(!frame.is_namespace() && !frame.holds_temporaries());
        assert_eq!(frame.frame_kind(), Some("frame"));
        let temporaries = Environment::for_temporaries(Rc::clone(&global));
        assert_eq!(temporaries.kind, Kind::Temporaries);
        assert!(!temporaries.is_namespace() && temporaries.holds_temporaries());
        assert_eq!(temporaries.frame_kind(), Some("frame of temporaries"));
        for frame in [&frame, &temporaries] {
            assert!(
                frame
                    .parent()
                    .is_some_and(|parent| Rc::ptr_eq(parent, &global))
            );
            assert_eq!(frame.charged_bytes(), None);
        }

        let host = Environment::host_namespace(Rc::clone(&global));
        assert_eq!(host.kind, Kind::HostNamespace);
        assert!(host.is_namespace() && !host.holds_temporaries());
        assert_eq!(host.frame_kind(), None);
        assert!(
            host.parent()
                .is_some_and(|parent| Rc::ptr_eq(parent, &global))
        );
        assert_eq!(host.heap_id(), global.heap_id(), "its parent's heap");
        assert!(
            host.rare.get().is_some(),
            "its rare tables are built eagerly"
        );
        // Charged, as a parentless namespace is (the owner's ruling (a) of
        // 2026-11-07 on #835's question 2).
        assert!(host.charged_bytes().is_some());
    }

    /// A host namespace's parent is a parentless namespace (#835): a frame,
    /// a frame of temporaries and another host namespace are refused.
    #[test]
    #[should_panic(expected = "a host namespace's parent is a parentless namespace")]
    fn a_host_namespace_over_a_frame_is_refused() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        let frame = Rc::new(Environment::child_frame(global));
        Environment::host_namespace(frame);
    }

    #[test]
    #[should_panic(expected = "a host namespace's parent is a parentless namespace")]
    fn a_host_namespace_over_a_frame_of_temporaries_is_refused() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        let temporaries = Rc::new(Environment::for_temporaries(global));
        Environment::host_namespace(temporaries);
    }

    #[test]
    #[should_panic(expected = "a host namespace's parent is a parentless namespace")]
    fn a_host_namespace_over_a_host_namespace_is_refused() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        let host = Rc::new(Environment::host_namespace(global));
        Environment::host_namespace(host);
    }

    /// What a frame is charged when a payload captures it (#991, ruling 6):
    /// `frame_bytes` against a sum written from `size_of` and
    /// `hash_table_bytes` over the frame's own capacities, read through the
    /// struct, for each shape it counts; and on a 64-bit target the numbers
    /// of the two common ones. Replaces #637's and #656's pins of the
    /// estimates it took the place of.
    #[test]
    fn frame_bytes_of_a_built_frame() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        let base = RC_COUNTS + size_of::<Environment>();
        let scoped_table = |f: &Environment| {
            hash_table_bytes::<Rc<str>, ScopedBindingList>(f.scoped_bindings.borrow().capacity())
        };
        let scopes_of = |ids: &[usize]| {
            let mut scopes = ScopeSet::new();
            for &id in ids {
                scopes.add_scope(crate::scope::ScopeId(id));
            }
            scopes
        };

        // 1. A call's frame: one parameter bound under its scopes.
        let call = Environment::child_frame(global.clone());
        call.bind_scoped_definition("x", scopes_of(&[3]), n(1));
        assert!(!call.bindings.borrow().slots.spilled());
        assert!(call.rare.get().is_none());
        assert_eq!(call.frame_bytes(), base + scoped_table(&call));
        #[cfg(target_pointer_width = "64")]
        assert_eq!(call.frame_bytes(), 572, "a call's frame changed size");

        // 2. A frame of temporaries binding three by name: the struct alone.
        let temporaries = Environment::for_temporaries(global.clone());
        for name in ["a", "b", "c"] {
            temporaries.bind(name, n(1));
        }
        assert_eq!(temporaries.frame_bytes(), base);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(temporaries.frame_bytes(), 200, "a frame changed size");

        // 3. Four by name: the slots spill out of line.
        let four = Environment::child_frame(global.clone());
        for name in ["a", "b", "c", "d"] {
            four.bind(name, n(1));
        }
        let slots = four.bindings.borrow().slots.capacity();
        assert!(four.bindings.borrow().slots.spilled());
        assert_eq!(
            four.frame_bytes(),
            base + slots * size_of::<(Rc<str>, TaggedValue)>()
        );

        // 4. Nine by name: and the index.
        let nine = Environment::child_frame(global.clone());
        for i in 0..9 {
            nine.bind(format!("v{i}"), n(1));
        }
        let (slots, index) = {
            let b = nine.bindings.borrow();
            (
                b.slots.capacity(),
                b.index.as_ref().expect("indexed").capacity(),
            )
        };
        assert_eq!(
            nine.frame_bytes(),
            base + slots * size_of::<(Rc<str>, TaggedValue)>()
                + size_of::<FxHashMap<Rc<str>, u32>>()
                + hash_table_bytes::<Rc<str>, u32>(index)
        );

        // 5. A scoped binding whose scope set has spilled.
        let wide = Environment::child_frame(global.clone());
        let many = scopes_of(&[1, 2, 3, 4]);
        assert!(many.heap_bytes() > 0);
        wide.bind_scoped_definition("x", many.clone(), n(1));
        assert_eq!(
            wide.frame_bytes(),
            base + scoped_table(&wide) + many.heap_bytes()
        );

        // 6. Two scoped bindings of one spelling: the list spills.
        let shadowed = Environment::child_frame(global.clone());
        shadowed.bind_with_scopes("x", scopes_of(&[1]), n(1));
        shadowed.bind_with_scopes("x", scopes_of(&[2]), n(2));
        let list = list_bytes(&shadowed.scoped_bindings.borrow()["x"]);
        assert!(list > 0);
        assert_eq!(
            shadowed.frame_bytes(),
            base + scoped_table(&shadowed) + list
        );

        // 7. A frame's import: the rare tables and its import vector.
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "exported", n(7));
        let cell = library.cell_of(&heap, "exported").unwrap();
        let importer = Environment::child_frame(global.clone());
        importer.frame_import(Rc::from("exported"), cell);
        let imports = importer
            .rare
            .get()
            .expect("an import makes the rare tables")
            .frame_imports
            .borrow()
            .capacity();
        assert!(imports > 0);
        assert_eq!(
            importer.frame_bytes(),
            base + size_of::<RareTables>() + imports * size_of::<Option<BindingCell>>()
        );

        // 8. One spelling bound under more than `FRAME_INDEX_ABOVE` scope
        // sets, as a macro-heavy body binds: the rare tables and the
        // spelling's scope index, its table and its buffers.
        let indexed = Environment::child_frame(global.clone());
        for k in 0..=FRAME_INDEX_ABOVE {
            indexed.define_with_scopes(&heap, "x", scopes_of(&[1000 + k]), n(k as i64));
        }
        let (index_table, index_buffers) = {
            let rare = indexed.rare.get().expect("an index makes the rare tables");
            let scoped_index = rare.scoped_index.borrow();
            assert_eq!(scoped_index.len(), 1, "the spelling is indexed");
            (
                hash_table_bytes::<Rc<str>, ScopeIndex>(scoped_index.capacity()),
                scoped_index
                    .values()
                    .map(ScopeIndex::buffer_bytes)
                    .sum::<usize>(),
            )
        };
        assert!(index_table > 0 && index_buffers > 0);
        let list = list_bytes(&indexed.scoped_bindings.borrow()["x"]);
        let sets: usize = indexed.scoped_bindings.borrow()["x"]
            .iter()
            .map(|b| b.scopes.heap_bytes())
            .sum();
        assert_eq!(
            indexed.frame_bytes(),
            base + scoped_table(&indexed)
                + list
                + sets
                + size_of::<RareTables>()
                + index_table
                + index_buffers
        );
    }

    /// A call's frame binding ten parameters under one scope set each, as the
    /// tree-walker binds a ten-parameter lambda's (#991, 4f.6b; #637's
    /// wide-frame churn): its scoped table grows past capacity 3 and 7 to
    /// 14, 16 buckets of an entry and a control byte, and nothing spills
    /// besides. 1,640 B on a 64-bit target, the figure the Scheme-level
    /// churn test in `gc_byte_trigger.rs` charges per call.
    #[test]
    fn frame_bytes_of_a_ten_parameter_frame() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        let call = Environment::child_frame(global);
        let scopes = ScopeSet::singleton(crate::scope::ScopeId(3));
        for p in ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"] {
            call.bind_with_scopes(p, scopes.clone(), n(1));
        }
        let capacity = call.scoped_bindings.borrow().capacity();
        assert_eq!(capacity, 14);
        assert_eq!(
            call.frame_bytes(),
            RC_COUNTS
                + size_of::<Environment>()
                + hash_table_bytes::<Rc<str>, ScopedBindingList>(capacity)
        );
        #[cfg(target_pointer_width = "64")]
        assert_eq!(
            call.frame_bytes(),
            1_640,
            "a ten-parameter frame changed size"
        );
    }

    /// Charging a frame charges every ancestor not yet charged this epoch,
    /// root first, and stamps each; a second charge of it, or of a frame
    /// above it, is nothing (#991, D9).
    #[test]
    fn stamping_is_parent_first() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        let mut chain = vec![Rc::new(Environment::child_frame(global.clone()))];
        for i in 0..3 {
            let frame = Environment::child_frame(chain.last().unwrap().clone());
            frame.bind(format!("v{i}"), n(i));
            chain.push(Rc::new(frame));
        }
        let sum: usize = chain.iter().map(|f| f.frame_bytes()).sum();
        let leaf = chain.last().unwrap();
        assert_eq!(leaf.charge_captured(1), sum);
        for frame in &chain {
            assert_eq!(frame.stamp(), 1 << STAMP_SHIFT | STAMP_CHARGED);
        }
        assert_eq!(global.stamp(), 0);
        assert_eq!(leaf.charge_captured(1), 0);
        assert_eq!(chain[1].charge_captured(1), 0);
        // A frame made under a charged one charges itself alone.
        let below = Environment::child_frame(leaf.clone());
        assert_eq!(below.charge_captured(1), below.frame_bytes());
    }

    /// A capture over a namespace charges nothing, and leaves its stamp 0.
    #[test]
    fn a_closure_over_a_namespace_charges_nothing() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        assert_eq!(global.charge_captured(1), 0);
        assert_eq!(global.stamp(), 0);
        assert_eq!(global.count_at_mark(1, 2), 0);
    }

    /// A stamp of an earlier epoch is out of the account: the frame is
    /// charged afresh, and its level flag goes with the stale stamp. The
    /// count at mark carries the level flag into the next epoch only where
    /// marking reaches the frame as a live continuation's level.
    #[test]
    fn a_stale_stamp_is_charged_afresh_and_loses_its_level_flag() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        let frame = Environment::child_frame(global);
        frame.set_stamp_for_test(4 << STAMP_SHIFT | STAMP_CHARGED | STAMP_LEVEL);
        assert!(!frame.charged_in(5));
        assert_eq!(frame.charge_captured(5), frame.frame_bytes());
        assert_eq!(frame.stamp(), 5 << STAMP_SHIFT | STAMP_CHARGED);
        assert!(frame.mark_level(5));
        assert!(!frame.mark_level(5));
        // The count at mark counts the frame, and holds its level back.
        assert_eq!(frame.count_at_mark(5, 6), frame.frame_bytes());
        assert_eq!(
            frame.stamp(),
            6 << STAMP_SHIFT | STAMP_CHARGED | STAMP_WAS_LEVEL
        );
        // Reached as a live continuation's level, the links count, once.
        assert_eq!(
            frame.count_level_at_mark(6),
            crate::cont_value::LEVEL_LINK_BYTES
        );
        assert_eq!(frame.count_level_at_mark(6), 0);
        assert_eq!(
            frame.stamp(),
            6 << STAMP_SHIFT | STAMP_CHARGED | STAMP_LEVEL
        );
        // Not reached so at the next marking: the links are not counted,
        // and a capture in the epoch after takes the level afresh.
        assert_eq!(frame.count_at_mark(6, 7), frame.frame_bytes());
        assert_eq!(
            frame.stamp(),
            7 << STAMP_SHIFT | STAMP_CHARGED | STAMP_WAS_LEVEL
        );
        assert_eq!(frame.charge_captured(7), 0);
        assert!(frame.mark_level(7));
        assert_eq!(
            frame.stamp(),
            7 << STAMP_SHIFT | STAMP_CHARGED | STAMP_LEVEL
        );
        // A frame that was no level counts no links, wherever it is reached.
        let other = Environment::child_frame(Rc::new(Environment::with_heap(&heap)));
        assert_eq!(other.charge_captured(7), other.frame_bytes());
        assert_eq!(other.count_at_mark(7, 8), other.frame_bytes());
        assert_eq!(other.count_level_at_mark(8), 0);
        assert_eq!(other.stamp(), 8 << STAMP_SHIFT | STAMP_CHARGED);
        // And a stale stamp counts nothing at mark, and is cleared.
        assert_eq!(frame.count_at_mark(9, 10), 0);
        assert_eq!(frame.stamp(), 0);
    }

    /// However many specifiers name a namespace, it is charged once; and its
    /// mutable specifier is one object.
    #[test]
    fn a_namespace_is_charged_once_however_many_specifiers_name_it() {
        let heap = new_shared_heap();
        let env = Rc::new(Environment::with_heap(&heap));
        let made = external(&heap);
        let first = env.mutable_specifier(&heap);
        for _ in 0..10 {
            assert_eq!(env.mutable_specifier(&heap), first);
            heap.borrow_mut()
                .alloc_environment_specifier(Rc::clone(&env), false);
        }
        assert_eq!(external(&heap), made);
    }
}

/// A host namespace's read-through records (#835): made only by
/// [`Environment::link_record`], never in a slot, reading through the
/// parent's record to whatever it names now, and adopted by a define or an
/// import in the host namespace. `LinkTable::link_in` calls `link_record`
/// for each name a unit the VM loads in a host namespace links (#836); these
/// tests call it directly, to pin each shape on its own.
#[cfg(test)]
mod read_through_tests {
    use super::*;
    use crate::NamespaceView;
    use crate::heap::new_shared_heap;
    use crate::heap::trace_sentinels::collect_only;

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    /// The global namespace binding `x` to 1, and a host namespace over it.
    fn global_and_host(heap: &SharedHeap) -> (Rc<Environment>, Rc<Environment>) {
        let global = Rc::new(Environment::with_heap(heap));
        global.define(heap, "x", n(1));
        let host = Rc::new(Environment::host_namespace(Rc::clone(&global)));
        (global, host)
    }

    /// What `record` resolves to now.
    fn resolved(heap: &SharedHeap, record: Record) -> TaggedValue {
        let h = heap.borrow();
        record.resolved_cell(&h).value(&h)
    }

    /// The host namespace's read-through table, if a linker made it.
    fn table(host: &Environment) -> Option<&RefCell<ReadThrough>> {
        host.rare
            .get()
            .and_then(|rare| rare.read_through.get())
            .map(|table| &**table)
    }

    fn holds(host: &Environment, name: &str) -> bool {
        table(host).is_some_and(|table| table.borrow().records.contains_key(name))
    }

    /// A parent's later store, import and define are each seen through the
    /// child record, which reads through the parent's one record the whole
    /// time: a store into its cell, and a re-point of it.
    #[test]
    fn a_read_through_record_reads_the_parents_later_define_and_import() {
        let heap = new_shared_heap();
        let (global, host) = global_and_host(&heap);
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "x", n(100));
        let child = host.link_record(&heap, "x").expect("the global binds x");
        let parent = global.local_record("x").unwrap();
        let reads_through_parent = || {
            let h = heap.borrow();
            child.parent_record(&h).map(Record::key) == Some(parent.key())
        };
        assert_eq!(resolved(&heap, child), n(1));
        assert!(reads_through_parent());

        // A store into the global's own cell.
        global.define(&heap, "x", n(2));
        assert_eq!(resolved(&heap, child), n(2));
        assert!(reads_through_parent());

        // An import over the definition: the global's record names the
        // library's cell.
        share(&heap, &global, "x", &library, "x");
        assert_eq!(resolved(&heap, child), n(100));
        assert!(reads_through_parent());

        // A definition over the import: a fresh cell of the global's own.
        global.define(&heap, "x", n(3));
        assert_eq!(resolved(&heap, child), n(3));
        assert_eq!(library.get(&heap, "x"), Some(n(100)));
        assert!(reads_through_parent());
        assert_eq!(global.local_record("x"), Some(parent), "one record");
    }

    /// A define in the host namespace adopts the read-through record: the
    /// same word, now a record of its own in a slot over a fresh cell. The
    /// global's record and cell are left alone, and the table lets go.
    #[test]
    fn a_child_define_repoints_the_read_through_record_and_leaves_the_parents() {
        let heap = new_shared_heap();
        let (global, host) = global_and_host(&heap);
        let global_cell = global.cell_of(&heap, "x").unwrap();
        let child = host.link_record(&heap, "x").unwrap();
        assert_eq!(host.counted(), (1, 0), "a record, over no cell of its own");

        host.define(&heap, "x", n(9));
        assert_eq!(
            host.local_record("x"),
            Some(child),
            "the record keeps its word"
        );
        {
            let h = heap.borrow();
            assert_eq!(child.parent_record(&h), None);
            assert!(child.cell(&h).owned_by(&h, host.env_id()));
            let parents = global.local_record("x").unwrap();
            assert_eq!(parents.cell(&h), global_cell);
            assert_eq!(global_cell.value(&h), n(1));
        }
        assert_eq!(resolved(&heap, child), n(9));
        assert_eq!(host.get(&heap, "x"), Some(n(9)));
        assert_eq!(global.get(&heap, "x"), Some(n(1)));
        assert!(!holds(&host, "x"), "the table let go of it");
        assert_eq!(host.counted(), (1, 1));
        assert_eq!(host.recount(&heap.borrow()), host.counted());
    }

    /// An import in the host namespace adopts the read-through record over
    /// the exporter's cell: what the library stores later the host reads,
    /// and the global's binding of the name is left alone.
    #[test]
    fn a_child_import_repoints_the_read_through_record_to_the_exporters_cell() {
        let heap = new_shared_heap();
        let (global, host) = global_and_host(&heap);
        global.define(&heap, "y", n(2));
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "y", n(20));
        let exported = library.cell_of(&heap, "y").unwrap();
        let child = host.link_record(&heap, "y").unwrap();

        host.import_cell(&heap, "y", exported);
        assert_eq!(host.local_record("y"), Some(child));
        assert_eq!(child.cell(&heap.borrow()), exported);
        assert!(!holds(&host, "y"));
        assert_eq!(host.get(&heap, "y"), Some(n(20)));

        library.define(&heap, "y", n(21));
        assert_eq!(
            host.get(&heap, "y"),
            Some(n(21)),
            "the library's later store"
        );
        assert_eq!(resolved(&heap, child), n(21));
        assert_eq!(global.get(&heap, "y"), Some(n(2)));
        assert_eq!(host.counted(), (1, 0), "an import makes no cell");
        assert_eq!(host.recount(&heap.borrow()), host.counted());
    }

    /// An assignment through a read-through record lands in its parent's
    /// cell, the location `resolved_cell` names; and an assignment by name
    /// in the host namespace, which does not bind the name, lands there too.
    #[test]
    fn a_set_through_a_read_through_record_stores_into_the_parents_cell() {
        let heap = new_shared_heap();
        let (global, host) = global_and_host(&heap);
        let child = host.link_record(&heap, "x").unwrap();
        {
            let mut h = heap.borrow_mut();
            let cell = child.resolved_cell(&h);
            cell.store(&mut h, n(5), Site::EnvSetSlot);
        }
        assert_eq!(global.get(&heap, "x"), Some(n(5)));

        host.set(&heap, "x", n(6)).unwrap();
        assert_eq!(resolved(&heap, child), n(6));
        assert_eq!(global.get(&heap, "x"), Some(n(6)));
        assert_eq!(host.local_slot("x"), None, "a set binds nothing here");
        assert!(holds(&host, "x"));
    }

    /// A read makes no record: none of the reads by name of a name only the
    /// parent binds makes the table, or counts a record.
    #[test]
    fn a_read_makes_no_read_through_record() {
        let heap = new_shared_heap();
        let (_global, host) = global_and_host(&heap);
        let records = heap.borrow().binding_records();
        let mut scopes = ScopeSet::new();
        scopes.add_scope(crate::scope::ScopeId(7));

        assert_eq!(host.get(&heap, "x"), Some(n(1)));
        assert_eq!(
            host.get_with_scopes(&heap, "x", &scopes).unwrap(),
            Some(n(1))
        );
        assert!(host.binding_location(&heap, "x").is_some());
        assert_eq!(host.cell_of(&heap, "x"), None, "through the parent");
        assert!(host.has("x"));
        assert!(host.local_names(&heap).is_empty());
        assert!(NamespaceView::of(&host).get(&heap, "x").is_some());

        assert!(table(&host).is_none(), "no read made the table");
        assert_eq!(heap.borrow().binding_records(), records);
        assert_eq!(host.counted(), (0, 0));
    }

    /// One read-through record per name, however often it is asked for. An
    /// own name answers its own record and a frame `None`. A name neither
    /// namespace binds answers a weak read-through record over the global
    /// namespace's placeholder, and a parentless namespace asked for a name
    /// it does not bind its placeholder (#836): each the same one when asked
    /// again, and in no slot.
    #[test]
    fn link_record_answers_one_record_per_name() {
        let heap = new_shared_heap();
        let (global, host) = global_and_host(&heap);

        let nowhere = host
            .link_record(&heap, "nowhere")
            .expect("a weak child over the global's placeholder (#836)");
        assert_eq!(host.link_record(&heap, "nowhere"), Some(nowhere));
        assert!(
            table(&host).is_some_and(|table| table.borrow().records.is_empty()),
            "the weak child names the table's cell and is not in the table"
        );
        assert_eq!(host.local_slot("nowhere"), None);
        assert_eq!(global.local_slot("nowhere"), None);

        host.define(&heap, "own", n(2));
        let own = host.local_record("own").unwrap();
        assert_eq!(host.link_record(&heap, "own"), Some(own));
        assert!(
            table(&host).is_some_and(|table| table.borrow().records.is_empty()),
            "an own name makes no child"
        );

        let first = host.link_record(&heap, "x").unwrap();
        let second = host.link_record(&heap, "x").unwrap();
        assert_eq!(first, second);
        assert_eq!(first.key(), second.key());
        assert_eq!(table(&host).unwrap().borrow().records.len(), 1);
        assert_eq!(
            host.counted(),
            (2, 1),
            "own's record and cell, and x's record"
        );
        assert_eq!(host.recount(&heap.borrow()), host.counted());

        let frame = Environment::child_frame(Rc::clone(&global));
        assert_eq!(frame.link_record(&heap, "x"), None, "a frame links nothing");
        let missing = global
            .link_record(&heap, "missing")
            .expect("a placeholder (#836)");
        assert_eq!(global.link_record(&heap, "missing"), Some(missing));
        assert_eq!(global.local_slot("missing"), None, "in no slot");
        assert_eq!(global.link_record(&heap, "x"), global.local_record("x"));
    }

    /// A name the host namespace reaches by a visible scoped definition of
    /// its own, over a name the global namespace binds in a slot, is left to
    /// be read by name: `get` finds it before the parent's binding, and a
    /// read-through record would read the parent's.
    #[test]
    fn link_record_leaves_a_host_scoped_definition_to_be_read_by_name() {
        let heap = new_shared_heap();
        let (global, host) = global_and_host(&heap);
        global.define(&heap, "y", n(2));

        let mut scopes = ScopeSet::new();
        scopes.add_scope(crate::scope::ScopeId(7));
        host.define_scoped_definition(&heap, "y", scopes, n(20));
        assert_eq!(host.get(&heap, "y"), Some(n(20)), "the scoped one first");
        assert_eq!(
            host.link_record(&heap, "y"),
            None,
            "a visible scoped definition here"
        );

        assert!(table(&host).is_none(), "it made no record");
    }

    /// The table is the host namespace's alone: once it drops, a collection
    /// rooted at the global namespace frees the read-through record and the
    /// cell it named, and keeps the global's record.
    #[test]
    fn a_read_through_record_dies_with_its_host_namespace() {
        let heap = new_shared_heap();
        let (global, host) = global_and_host(&heap);
        let child = host.link_record(&heap, "x").unwrap();
        let unbound = table(&host).unwrap().borrow().unbound;
        let parent = global.local_record("x").unwrap();
        assert_eq!(heap.borrow().binding_records(), 2);
        drop(host);
        assert_eq!(
            heap.borrow().binding_records(),
            1,
            "given back with the host"
        );

        collect_only(&mut heap.borrow_mut(), |visitor| {
            crate::heap::walks::env(visitor, &global)
        });
        let h = heap.borrow();
        assert!(h.was_swept(child.word()), "the child record");
        assert!(h.was_swept(unbound.word()), "its cell");
        assert!(!h.was_swept(parent.word()));
        assert_eq!(parent.value(&h), n(1));
    }

    /// A read-through record's cell names no binding, and a check build
    /// refuses to read it as a record of its own.
    #[test]
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[should_panic(expected = "read-through")]
    fn a_read_through_record_read_as_its_own_panics() {
        let heap = new_shared_heap();
        let (_global, host) = global_and_host(&heap);
        let child = host.link_record(&heap, "x").unwrap();
        let h = heap.borrow();
        let _ = child.cell(&h);
    }

    /// A read-through record is in no slot, so nothing that asks for this
    /// namespace's own bindings sees it: `local_slot`, which the VM's
    /// `define_global` and `resolve_primitive_calls` gate on, the name
    /// lists, and `cell_of`. A define puts it in a slot, with its word.
    #[test]
    fn a_read_through_record_is_no_own_binding() {
        let heap = new_shared_heap();
        let (_global, host) = global_and_host(&heap);
        let child = host.link_record(&heap, "x").unwrap();

        assert_eq!(host.local_slot("x"), None);
        assert_eq!(NamespaceView::of(&host).local_slot("x"), None);
        assert!(!host.local_names(&heap).iter().any(|name| name == "x"));
        assert!(!host.bindings(&heap).iter().any(|(name, _)| name == "x"));
        assert!(!host.cells(&heap).iter().any(|(name, _)| name == "x"));
        assert_eq!(host.cell_of(&heap, "x"), None);

        host.define(&heap, "x", n(1));
        let slot = host.local_slot("x").expect("a define binds it here");
        assert_eq!(host.bindings.borrow().read_slot(slot), child.word());
        assert_eq!(host.local_names(&heap), vec!["x".to_string()]);
    }
}

#[cfg(test)]
mod placeholder_tests {
    //! Placeholders and weak read-through records (#836): adopted by every
    //! bind, kept while linked, dropped by the sweep's pass once nothing
    //! links them, and counted in the heap's sums by their stores.
    use super::*;
    use crate::heap::new_shared_heap;
    use crate::heap::trace_sentinels::collect_only;
    use crate::link_table::LinkTable;

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    /// The heap's sums of binding records and cells.
    fn sums(heap: &SharedHeap) -> (usize, usize) {
        let h = heap.borrow();
        (h.binding_records(), h.cells())
    }

    /// What `env`'s placeholder store counts, if it has one.
    fn stored(env: &Environment) -> (usize, usize) {
        env.weak_entries().map_or((0, 0), PlaceholderStore::counted)
    }

    /// Whether `env`'s placeholder store holds `name`.
    fn in_store(env: &Environment, name: &str) -> bool {
        env.weak_entries()
            .is_some_and(|store| store.get(name).is_some())
    }

    /// Whether `host`'s table of strong read-through records holds `name`.
    fn in_read_through(host: &Environment, name: &str) -> bool {
        host.rare
            .get()
            .and_then(|rare| rare.read_through.get())
            .is_some_and(|table| table.borrow().records.contains_key(name))
    }

    /// What `env`'s placeholder store has charged, if it has one.
    fn store_charged(env: &Environment) -> usize {
        env.weak_entries().map_or(0, PlaceholderStore::charged)
    }

    /// What a store charges for holding `name`: an `Rc<str>`'s two counts
    /// and its bytes. An entry taken out gives back exactly these, at once,
    /// since the store's table keeps its capacity.
    fn name_bytes(name: &str) -> usize {
        RC_COUNTS + name.len()
    }

    /// Every count agrees: each namespace's running sums with its tables,
    /// each store's with its entries, the heap's sums with theirs, and the
    /// heap's external bytes with what the namespaces and their stores have
    /// charged. `envs` is every namespace alive on `heap`.
    fn assert_counts_agree(heap: &SharedHeap, envs: &[&Environment]) {
        let h = heap.borrow();
        let mut total = (0, 0);
        let mut charged = 0;
        for env in envs {
            assert_eq!(env.recount(&h), env.counted(), "a namespace's sums");
            if let Some(store) = env.weak_entries() {
                assert_eq!(store.recount(&h), store.counted(), "a store's sums");
            }
            let ((records, cells), (in_store, its_cells)) = (env.counted(), stored(env));
            total = (total.0 + records + in_store, total.1 + cells + its_cells);
            charged += env.charged_bytes().expect("a namespace") + store_charged(env);
        }
        assert_eq!(
            (h.binding_records(), h.cells()),
            total,
            "the heap's sums are the namespaces' and their stores'"
        );
        assert_eq!(
            h.external_bytes(),
            charged,
            "the heap's external bytes are the namespaces' and their stores' charges"
        );
    }

    /// Whether the record or cell `word` named was freed.
    fn freed(heap: &SharedHeap, word: TaggedValue) -> bool {
        heap.borrow().was_swept(word)
    }

    /// The global namespace binding `x` to 1, and a host namespace over it.
    fn global_and_host(heap: &SharedHeap) -> (Rc<Environment>, Rc<Environment>) {
        let global = Rc::new(Environment::with_heap(heap));
        global.define(heap, "x", n(1));
        let host = Rc::new(Environment::host_namespace(Rc::clone(&global)));
        (global, host)
    }

    /// What `record` resolves to now.
    fn resolved(heap: &SharedHeap, record: Record) -> TaggedValue {
        let h = heap.borrow();
        record.resolved_cell(&h).value(&h)
    }

    /// A define adopts a placeholder: its word, in a fresh slot, flags 0,
    /// over a fresh cell of the namespace's own holding the value, so code
    /// that linked it reads the binding from now on. The store lets go of a
    /// record and a cell and the namespace counts them, so the heap's sums
    /// do not move, and gives back its name's bytes at once. Bound, it is
    /// never dropped: a collection rooted at the namespace alone keeps it,
    /// and frees the placeholder's own cell.
    #[test]
    fn a_define_adopts_a_placeholder_and_keeps_its_word() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let placeholder = ns.link_record(&heap, "later").expect("a placeholder");
        let unbound = heap.borrow().record_cell(placeholder.word());
        let before = sums(&heap);
        let (records, cells) = ns.counted();
        assert_eq!(stored(&ns), (1, 1));
        let store_before = store_charged(&ns);

        ns.define(&heap, "later", n(5));
        assert_eq!(
            store_before - store_charged(&ns),
            name_bytes("later"),
            "the store gives back its name's bytes"
        );
        assert_eq!(
            ns.local_record("later"),
            Some(placeholder),
            "its word, in a slot"
        );
        {
            let h = heap.borrow();
            assert!(placeholder.is_own(&h), "its flag cleared");
            let cell = placeholder.cell(&h);
            assert!(cell.owned_by(&h, ns.env_id()));
            assert_ne!(cell.word(), unbound, "a fresh cell");
            assert_eq!(cell.value(&h), n(5));
        }
        assert_eq!(ns.get(&heap, "later"), Some(n(5)));
        assert!(!ns.holds_placeholder("later"));
        assert_eq!(stored(&ns), (0, 0), "the store let go of it");
        assert_eq!(sums(&heap), before, "moved from the store to the namespace");
        assert_eq!(ns.counted(), (records + 1, cells + 1));
        assert_counts_agree(&heap, &[&ns]);
        assert_eq!(ns.link_record(&heap, "later"), Some(placeholder));

        collect_only(&mut heap.borrow_mut(), |visitor| {
            crate::heap::walks::env(visitor, &ns)
        });
        assert!(
            !freed(&heap, placeholder.word()),
            "a bound placeholder stays"
        );
        assert!(freed(&heap, unbound), "its own cell is garbage");
        assert_eq!(ns.get(&heap, "later"), Some(n(5)));
        assert_counts_agree(&heap, &[&ns]);
    }

    /// An import adopts a placeholder: its word, in a fresh slot, re-pointed
    /// at the exporter's cell, so what the library assigns later the code
    /// that linked it reads. The namespace counts a record and no cell, so
    /// the heap's cells fall by the placeholder's own. A cell of the
    /// namespace's own imported under a placeholder's name is copied, as
    /// `define` would, and adopts it the same way.
    #[test]
    fn an_import_adopts_a_placeholder_over_the_exporters_cell() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "v", n(20));
        let exported = library.cell_of(&heap, "v").unwrap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let placeholder = ns.link_record(&heap, "later").expect("a placeholder");
        let (records, cells) = sums(&heap);
        let counted = ns.counted();
        let store_before = store_charged(&ns);

        ns.import_cell(&heap, "later", exported);
        assert_eq!(ns.local_record("later"), Some(placeholder));
        assert_eq!(
            store_before - store_charged(&ns),
            name_bytes("later"),
            "the store gives back its name's bytes"
        );
        {
            let h = heap.borrow();
            assert!(placeholder.is_own(&h), "its flag cleared");
            assert_eq!(placeholder.cell(&h), exported);
        }
        library.define(&heap, "v", n(21));
        assert_eq!(ns.get(&heap, "later"), Some(n(21)), "the library's store");
        assert_eq!(stored(&ns), (0, 0));
        assert_eq!(sums(&heap), (records, cells - 1), "its own cell let go");
        assert_eq!(ns.counted(), (counted.0 + 1, counted.1));
        assert_counts_agree(&heap, &[&library, &ns]);

        ns.define(&heap, "own", n(7));
        let own = ns.cell_of(&heap, "own").unwrap();
        let copied = ns.link_record(&heap, "copied").expect("a placeholder");
        let store_before = store_charged(&ns);
        ns.import_cell(&heap, "copied", own);
        assert_eq!(ns.local_record("copied"), Some(copied));
        assert_eq!(store_before - store_charged(&ns), name_bytes("copied"));
        {
            let h = heap.borrow();
            assert_ne!(copied.cell(&h), own, "a copy");
            assert!(copied.cell(&h).owned_by(&h, ns.env_id()));
        }
        assert_eq!(ns.get(&heap, "copied"), Some(n(7)));
        assert_counts_agree(&heap, &[&library, &ns]);
    }

    /// A host namespace that links a name its parent does not bind (R7)
    /// gets a weak read-through record over the parent's placeholder, in its
    /// store and not its table, counted there, and the same one when asked
    /// again. Once the parent binds the name, adopting the placeholder, the
    /// record reads the binding through it, and the next link promotes it
    /// into the table, counted by the namespace from then. One of the two
    /// tables holds it at every step, never both (S9). The host namespace
    /// is charged the read-through table its first weak record makes for
    /// the cell it names, and each store gives back a name's bytes at once
    /// as the parent adopts its placeholder and as the record is promoted.
    /// A name the parent reaches by a visible scoped definition gets neither
    /// a record nor a placeholder.
    #[test]
    fn a_host_links_a_weak_child_over_the_parents_placeholder_and_promotes_it() {
        let heap = new_shared_heap();
        let (global, host) = global_and_host(&heap);
        let (records, cells) = sums(&heap);
        let counted = (global.counted(), host.counted());
        let one_table = |name: &str| {
            assert!(
                !(in_read_through(&host, name) && in_store(&host, name)),
                "{name} in both of the host's tables"
            );
        };
        let unlinked = host.charged_bytes().unwrap();

        let child = host.link_record(&heap, "y").expect("a weak child");
        assert!(
            host.charged_bytes().unwrap() >= unlinked + size_of::<RefCell<ReadThrough>>(),
            "the read-through table is charged"
        );
        let placeholder = global
            .weak_entries()
            .and_then(|store| store.get("y"))
            .expect("the global's placeholder");
        {
            let h = heap.borrow();
            assert_eq!(child.parent_record(&h), Some(placeholder));
            assert!(placeholder.is_placeholder(&h));
        }
        assert!(in_store(&host, "y") && !in_read_through(&host, "y"), "weak");
        one_table("y");
        assert_eq!(
            sums(&heap),
            (records + 2, cells + 1),
            "the child, and the placeholder and its cell"
        );
        assert_eq!(
            (global.counted(), host.counted()),
            counted,
            "the stores count them"
        );
        assert_eq!(host.link_record(&heap, "y"), Some(child), "the same one");
        assert_counts_agree(&heap, &[&global, &host]);

        let global_store = store_charged(&global);
        global.define(&heap, "y", n(5));
        assert_eq!(global.local_record("y"), Some(placeholder), "adopted");
        assert_eq!(global_store - store_charged(&global), name_bytes("y"));
        assert_eq!(resolved(&heap, child), n(5), "read through it");
        assert!(in_store(&host, "y"), "still weak until linked again");
        one_table("y");
        assert_counts_agree(&heap, &[&global, &host]);

        let (host_records, host_cells) = host.counted();
        let host_store = store_charged(&host);
        assert_eq!(
            host.link_record(&heap, "y"),
            Some(child),
            "promoted, not remade"
        );
        assert_eq!(
            host_store - store_charged(&host),
            name_bytes("y"),
            "the host's store gives back the promoted record's name"
        );
        assert!(in_read_through(&host, "y") && !in_store(&host, "y"));
        one_table("y");
        assert_eq!(host.counted(), (host_records + 1, host_cells));
        assert_eq!(sums(&heap), (records + 2, cells + 1));
        assert_counts_agree(&heap, &[&global, &host]);

        let mut scopes = ScopeSet::new();
        scopes.add_scope(crate::scope::ScopeId(7));
        global.define_scoped_definition(&heap, "visible", scopes, n(100));
        assert_eq!(host.get(&heap, "visible"), Some(n(100)));
        assert_eq!(host.link_record(&heap, "visible"), None, "read by name");
        assert!(!in_store(&global, "visible") && !in_store(&host, "visible"));
        assert!(!in_read_through(&host, "visible"));
        assert_counts_agree(&heap, &[&global, &host]);
    }

    /// #836's question 11, the departure from SD3 the owner's ruling (a) of
    /// 2026-11-08 accepts: a weak read-through record whose parent
    /// placeholder was bound since stays weak until it is linked again, so
    /// a collection that no link table marks it in drops it, and keeps the
    /// parent's record, bound in its slot. The next link makes a strong
    /// record over that.
    #[test]
    fn an_unlinked_weak_child_over_a_parent_bound_since_is_dropped() {
        let heap = new_shared_heap();
        let (global, host) = global_and_host(&heap);
        let child = host.link_record(&heap, "z").expect("a weak child");
        global.define(&heap, "z", n(3));
        let parent = global.local_record("z").unwrap();

        collect_only(&mut heap.borrow_mut(), |visitor| {
            crate::heap::walks::env(visitor, &global);
            crate::heap::walks::env(visitor, &host);
        });
        assert!(
            freed(&heap, child.word()),
            "dropped, though its parent is bound"
        );
        assert!(!freed(&heap, parent.word()));
        assert!(!in_store(&host, "z"));
        assert_eq!(global.get(&heap, "z"), Some(n(3)));
        assert_counts_agree(&heap, &[&global, &host]);

        let strong = host.link_record(&heap, "z").expect("a strong child");
        assert!(in_read_through(&host, "z") && !in_store(&host, "z"));
        assert_eq!(strong.parent_record(&heap.borrow()), Some(parent));
        assert_eq!(resolved(&heap, strong), n(3));
        assert_counts_agree(&heap, &[&global, &host]);
    }

    /// A weak read-through record goes alone: while code linked in the
    /// parent links its placeholder, a collection that marks the
    /// placeholder through that link table, and not the record, drops the
    /// record and keeps the placeholder in the parent's store.
    #[test]
    fn a_weak_child_goes_alone_while_its_parents_placeholder_is_linked() {
        let heap = new_shared_heap();
        let (global, host) = global_and_host(&heap);
        let child = host.link_record(&heap, "w").expect("a weak child");
        let linked = LinkTable::new(vec![Rc::<str>::from("w")].into_boxed_slice());
        linked.link_in(&heap, &global);
        let placeholder = Record::from_word(linked.entry(0));
        assert_eq!(child.parent_record(&heap.borrow()), Some(placeholder));

        collect_only(&mut heap.borrow_mut(), |visitor| {
            crate::heap::walks::env(visitor, &global);
            crate::heap::walks::env(visitor, &host);
            linked.trace(visitor);
        });
        assert!(freed(&heap, child.word()), "the record goes");
        assert!(!freed(&heap, placeholder.word()), "its parent stays");
        assert!(in_store(&global, "w") && !in_store(&host, "w"));
        assert_counts_agree(&heap, &[&global, &host]);
    }

    /// A define in the host namespace adopts its weak read-through record
    /// as it does a strong one: the record's word, in a slot, flags 0, over
    /// a fresh cell; the host's store lets go of it, and the namespace counts
    /// a record and a cell. The parent's placeholder it read through is
    /// left, and dropped by the next collection nothing links it in. An
    /// import adopts one the same way, over the exporter's cell, counting a
    /// record and no cell.
    #[test]
    fn a_host_define_or_import_adopts_its_weak_child() {
        let heap = new_shared_heap();
        let (global, host) = global_and_host(&heap);
        let child = host.link_record(&heap, "y").expect("a weak child");
        let placeholder = global
            .weak_entries()
            .and_then(|store| store.get("y"))
            .unwrap();
        let (records, cells) = host.counted();
        let host_store = store_charged(&host);

        host.define(&heap, "y", n(9));
        assert_eq!(host.local_record("y"), Some(child), "its word, in a slot");
        assert_eq!(
            host_store - store_charged(&host),
            name_bytes("y"),
            "the host's store gives back its name's bytes"
        );
        {
            let h = heap.borrow();
            assert!(child.is_own(&h), "an own record now");
            assert!(child.cell(&h).owned_by(&h, host.env_id()));
            assert_eq!(child.value(&h), n(9));
        }
        assert!(!in_store(&host, "y") && !in_read_through(&host, "y"));
        assert_eq!(host.counted(), (records + 1, cells + 1));
        assert_eq!(global.get(&heap, "y"), None);
        assert_counts_agree(&heap, &[&global, &host]);

        collect_only(&mut heap.borrow_mut(), |visitor| {
            crate::heap::walks::env(visitor, &global);
            crate::heap::walks::env(visitor, &host);
        });
        assert!(
            freed(&heap, placeholder.word()),
            "the placeholder, orphaned"
        );
        assert!(!freed(&heap, child.word()));
        assert!(!in_store(&global, "y"));
        assert_eq!(host.get(&heap, "y"), Some(n(9)));
        assert_counts_agree(&heap, &[&global, &host]);

        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "v", n(20));
        let exported = library.cell_of(&heap, "v").unwrap();
        let imported = host.link_record(&heap, "y2").expect("a weak child");
        let (records, cells) = host.counted();
        let host_store = store_charged(&host);
        host.import_cell(&heap, "y2", exported);
        assert_eq!(host.local_record("y2"), Some(imported));
        assert_eq!(host_store - store_charged(&host), name_bytes("y2"));
        {
            let h = heap.borrow();
            assert!(imported.is_own(&h), "an own record now");
            assert_eq!(imported.cell(&h), exported);
        }
        assert_eq!(
            host.counted(),
            (records + 1, cells),
            "an import makes no cell"
        );
        assert!(!in_store(&host, "y2"));
        assert_eq!(host.get(&heap, "y2"), Some(n(20)));
        assert_counts_agree(&heap, &[&global, &host, &library]);
    }

    /// A scoped definition of a name a placeholder holds leaves it in its
    /// store (S14): flagged and over `UNBOUND` still, in no slot, while a
    /// read under the scopes finds the scoped binding, as before. Only a
    /// define or an import by name adopts one.
    #[test]
    fn a_scoped_definition_leaves_the_placeholder_in_its_store() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let placeholder = ns.link_record(&heap, "foo").expect("a placeholder");
        let mut scopes = ScopeSet::new();
        scopes.add_scope(ScopeId(7));
        ns.define_with_scopes(&heap, "foo", scopes.clone(), n(4));

        assert!(in_store(&ns, "foo"));
        {
            let h = heap.borrow();
            assert!(placeholder.is_placeholder(&h));
            assert_eq!(placeholder.value(&h), TaggedValue::UNBOUND);
        }
        assert_eq!(
            ns.get_with_scopes(&heap, "foo", &scopes).unwrap(),
            Some(n(4))
        );
        assert_eq!(ns.local_slot("foo"), None);
        assert_eq!(ns.link_record(&heap, "foo"), Some(placeholder));
        assert_counts_agree(&heap, &[&ns]);
    }

    /// A host namespace dropped while its store still holds weak
    /// read-through records, none adopted, promoted or dropped by a pass,
    /// gives back everything it and its store took: its store's drop lets
    /// go of a record each and no cell, and its charge. The heap's sums
    /// and external bytes return to what they were before the host
    /// namespace, and its parent's placeholders stay in the parent's store.
    #[test]
    fn a_host_namespace_s_drop_gives_back_its_weak_children() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        global.define(&heap, "x", n(1));
        for name in ["y", "z"] {
            global.link_record(&heap, name).expect("a placeholder");
        }
        let held = || {
            let h = heap.borrow();
            (
                h.namespaces(),
                h.binding_records(),
                h.cells(),
                h.external_bytes(),
            )
        };
        let before = held();

        let host = Rc::new(Environment::host_namespace(Rc::clone(&global)));
        for name in ["y", "z"] {
            host.link_record(&heap, name).expect("a weak child");
        }
        assert!(in_store(&host, "y") && in_store(&host, "z"));
        assert_eq!(stored(&host), (2, 0), "a record each, and no cell");
        assert_counts_agree(&heap, &[&global, &host]);

        drop(host);
        assert_eq!(held(), before, "everything given back");
        assert!(in_store(&global, "y") && in_store(&global, "z"));
        assert_counts_agree(&heap, &[&global]);
    }

    /// `append_slot`'s check (Rule 1, #836): the one writer of a namespace's
    /// slots refuses a placeholder, as an adoption that left its flag set
    /// would hand it, so no slot holds a record the sweep's pass could drop.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "a slot for \"later\" given a placeholder or a read-through record")]
    fn a_check_build_refuses_a_placeholder_in_a_slot() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let placeholder = ns.link_record(&heap, "later").expect("a placeholder");
        ns.append_slot(&heap.borrow(), Rc::from("later"), placeholder.word());
    }

    /// `insert_scoped_record`'s assertion (#836): a visible scoped
    /// definition, which only the tree-walker makes, and it links nothing,
    /// is refused over a host namespace's weak read-through record, as over
    /// a strong one.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "a visible scoped definition over a read-through record")]
    fn a_visible_scoped_definition_over_a_weak_child_is_refused() {
        let heap = new_shared_heap();
        let (_global, host) = global_and_host(&heap);
        host.link_record(&heap, "w").expect("a weak child");
        let mut scopes = ScopeSet::new();
        scopes.add_scope(ScopeId(7));
        host.define_scoped_definition(&heap, "w", scopes, n(1));
    }
}

#[cfg(test)]
mod layout_tests {
    /// Not a style rule: this struct's size is a measured cost. The
    /// tree-walker allocates one per call and per `let`-bound temporary, and
    /// 8 bytes here — 256 to 264, past four cache lines — was 3–4% of that
    /// backend's running time on programs that never touched what the bytes
    /// were for (`Environment::rare` has the numbers). A table that only a
    /// global or library environment fills belongs in `RareTables`.
    ///
    /// 184 bytes since #837's second PR took the macro-expansion alias
    /// table (40 bytes) and its latch out; 224 before.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn environment_size_is_watched() {
        let size = std::mem::size_of::<super::Environment>();
        assert!(
            size <= 184,
            "Environment grew to {size} bytes; measure the tree-walker before raising this"
        );
    }
}

/// Every edge the collector follows out of an environment, each to a value
/// nothing else reaches (#623): a plain binding, a scoped one, a frame's
/// imported cell (#834), the mutable specifier, and the parent's binding.
/// The environment is built by a struct literal, so a new field breaks this
/// test as well as `for_each_gc_edge`; the reads before the collection show
/// the literal is the environment the API would build.
#[cfg(test)]
mod gc_edge_tests {
    use super::*;
    use crate::heap::new_shared_heap;
    use crate::heap::sentinels::Sentinels;
    use crate::heap::trace_sentinels::collect_only;
    use crate::scope::ScopeId;
    use smallvec::smallvec;

    #[test]
    fn environment_edges() {
        let heap = new_shared_heap();
        let mut h = heap.borrow_mut();
        let mut s = Sentinels::new(&mut h);
        let plain = s.pair(&mut h, "Environment.bindings");
        let scoped = s.vector(&mut h, "Environment.scoped_bindings");
        let imported = s.object(&mut h, "Environment.rare: RareTables.frame_imports");
        let specifier = s.object(&mut h, "Environment.rare: RareTables.specifier");
        let inherited = s.pair(&mut h, "Environment.parent");
        drop(h);

        let parent = Rc::new(Environment::with_heap(&heap));
        parent.define(&heap, "inherited", inherited);
        // The library itself is never traced: the frame's import keeps its
        // cell, and so the value, alone.
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "exported", imported);
        let exported = library.cell_of(&heap, "exported").unwrap();

        let mut scopes = ScopeSet::new();
        scopes.add_scope(ScopeId(7));
        let mut scoped_table = ScopedTable::default();
        scoped_table.insert(
            Rc::from("hidden"),
            smallvec![ScopedBinding {
                scopes: scopes.clone(),
                tagged_value: scoped,
                visible_by_name: true,
                weak: false,
            }],
        );
        let env = Environment {
            heap_id: heap.borrow().id(),
            bindings: RefCell::new(Bindings {
                slots: smallvec![
                    (Rc::from("plain"), plain),
                    (Rc::from("exported"), TaggedValue::IMPORTED),
                ],
                index: None,
            }),
            env_id: fresh_env_id(),
            scoped_bindings: RefCell::new(scoped_table),
            has_visible_scoped: Cell::new(true),
            scoped_spills: Cell::new(true),
            kind: Kind::Frame,
            frame: Kind::Frame.frame_flag(),
            stamp: Cell::new(0),
            rare: RareCell::new(OnceCell::from(Box::new(RareTables {
                introduced_global_names: RefCell::default(),
                scoped_index: RefCell::default(),
                frame_imports: RefCell::new(vec![None, Some(exported)]),
                specifier: Cell::new(Some(specifier)),
                namespace: None,
                // A host namespace's: `read_through_edges`.
                read_through: OnceCell::new(),
                // Weak, never traced (#836): a namespace's alone.
                placeholders: OnceCell::new(),
            }))),
            parent: Some(parent),
        };
        assert_eq!(env.get(&heap, "plain"), Some(plain));
        assert_eq!(
            env.get_with_scopes(&heap, "hidden", &scopes).unwrap(),
            Some(scoped)
        );
        assert_eq!(env.get(&heap, "exported"), Some(imported));
        assert_eq!(env.get(&heap, "inherited"), Some(inherited));
        let env = Rc::new(env);
        assert_eq!(env.mutable_specifier(&heap), specifier);

        let mut h = heap.borrow_mut();
        collect_only(&mut h, |visitor| crate::heap::walks::env(visitor, &env));
        s.assert_survived(&h);
    }

    /// A host namespace's read-through table (#835), every edge: the cell
    /// its records name, and each record, whose parent is its
    /// parent's record, which holds the parent's cell and its value. The
    /// parent namespace whose record it reads through is dropped and the
    /// host's own parent is empty, so the table alone reaches either
    /// sentinel. Built by a struct literal; the reads before the collection
    /// show the table is what `link_record` would have made.
    #[test]
    fn read_through_edges() {
        let heap = new_shared_heap();
        let mut h = heap.borrow_mut();
        let mut s = Sentinels::new(&mut h);
        let unbound = s.pair(
            &mut h,
            "Environment.rare: RareTables.read_through: ReadThrough.unbound",
        );
        let inherited = s.vector(
            &mut h,
            "Environment.rare: RareTables.read_through: ReadThrough.records, through the parent's record",
        );
        let unbound = BindingCell::free(&mut h, unbound);
        drop(h);

        let child = {
            let elsewhere = Rc::new(Environment::with_heap(&heap));
            elsewhere.define(&heap, "x", inherited);
            let parent = elsewhere.local_record("x").unwrap();
            let mut h = heap.borrow_mut();
            let marker = BindingCell::free(&mut h, TaggedValue::UNBOUND);
            Record::read_through(&mut h, marker, parent)
        };
        let mut records = FxHashMap::default();
        records.insert(Rc::from("x"), child);
        let empty = Rc::new(Environment::with_heap(&heap));
        let env = Rc::new(Environment {
            heap_id: heap.borrow().id(),
            bindings: RefCell::new(Bindings::default()),
            env_id: fresh_env_id(),
            scoped_bindings: RefCell::new(ScopedTable::default()),
            has_visible_scoped: Cell::new(false),
            scoped_spills: Cell::new(false),
            kind: Kind::HostNamespace,
            frame: Kind::HostNamespace.frame_flag(),
            stamp: Cell::new(0),
            rare: RareCell::new(OnceCell::from(Box::new(RareTables {
                read_through: OnceCell::from(Box::new(RefCell::new(ReadThrough {
                    unbound,
                    records,
                }))),
                ..RareTables::default()
            }))),
            parent: Some(empty),
        });
        assert_eq!(env.recount(&heap.borrow()), (1, 0), "one record, no cell");
        assert_eq!(env.local_slot("x"), None, "in no slot");
        assert_eq!(
            child.resolved_cell(&heap.borrow()).value(&heap.borrow()),
            inherited
        );

        let mut h = heap.borrow_mut();
        collect_only(&mut h, |visitor| crate::heap::walks::env(visitor, &env));
        s.assert_survived(&h);
        assert_eq!(child.resolved_cell(&h).value(&h), inherited);
    }

    /// A namespace's slot and scoped entry each hold a record, which holds
    /// its cell, which holds the value (#834): the collector marks all three
    /// from the namespace's trace alone, with no trace code of the records'
    /// own.
    #[test]
    fn a_namespace_record_keeps_its_cell_and_value() {
        let heap = new_shared_heap();
        let mut h = heap.borrow_mut();
        let mut s = Sentinels::new(&mut h);
        let slotted = s.pair(&mut h, "Environment.bindings: a slot's record's cell");
        let scoped = s.vector(
            &mut h,
            "Environment.scoped_bindings: an entry's record's cell",
        );
        drop(h);

        let ns = Rc::new(Environment::with_heap(&heap));
        ns.define(&heap, "slotted", slotted);
        let mut identity = ScopeSet::new();
        identity.add_scope(ScopeId(9));
        // A name-visible one: an entry only its scopes reach is held weakly
        // (`introduced.rs`'s tests).
        ns.define_scoped_definition(&heap, "scoped", identity.clone(), scoped);
        assert!(ns.local_record("slotted").is_some());

        collect_only(&mut heap.borrow_mut(), |visitor| {
            crate::heap::walks::env(visitor, &ns)
        });
        s.assert_survived(&heap.borrow());
        assert_eq!(ns.get(&heap, "slotted"), Some(slotted));
        assert_eq!(
            ns.get_with_scopes(&heap, "scoped", &identity).unwrap(),
            Some(scoped)
        );
    }

    /// A cell an importer's record names outlives the namespace that made
    /// it (#834): the importer holds the cell and not its exporter, so once
    /// the exporter drops, a collection rooted at the importer alone keeps
    /// the cell and its value.
    #[test]
    fn a_cell_only_an_importer_holds_outlives_its_exporter() {
        let heap = new_shared_heap();
        let mut h = heap.borrow_mut();
        let mut s = Sentinels::new(&mut h);
        let exported = s.string(&mut h, "an imported cell, its exporter dropped");
        drop(h);

        let importer = Rc::new(Environment::with_heap(&heap));
        let cell = {
            let exporter = Rc::new(Environment::with_heap(&heap));
            exporter.define(&heap, "exported", exported);
            let cell = exporter.cell_of(&heap, "exported").unwrap();
            importer.import_cell(&heap, "imported", cell);
            cell
        };
        assert_eq!(heap.borrow().namespaces(), 1, "the exporter dropped");

        collect_only(&mut heap.borrow_mut(), |visitor| {
            crate::heap::walks::env(visitor, &importer)
        });
        s.assert_survived(&heap.borrow());
        assert_eq!(importer.get(&heap, "imported"), Some(exported));
        assert_eq!(importer.cell_of(&heap, "imported"), Some(cell));
    }

    /// The stale-reference check (#621) guards a read through a record
    /// (#834, critique D4): a namespace's record and cell, once the
    /// namespace drops and a collection sweeps them, panic as freed when
    /// read, before anything is allocated in their slots. Every read goes
    /// through `Record::value` and `BindingCell::value`, so an unchecked
    /// fast read added later fails here.
    #[test]
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn a_freed_record_is_refused_in_a_check_build() {
        use std::panic::{AssertUnwindSafe, catch_unwind};

        /// The message of the panic `read` raises.
        fn refused(read: impl FnOnce()) -> String {
            let payload = catch_unwind(AssertUnwindSafe(read)).expect_err("a panic");
            match payload.downcast::<String>() {
                Ok(message) => *message,
                Err(payload) => payload
                    .downcast_ref::<&str>()
                    .map(|message| message.to_string())
                    .unwrap_or_default(),
            }
        }

        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        ns.define(&heap, "x", TaggedValue::fixnum(1));
        let record = ns.local_record("x").unwrap();
        let cell = ns.cell_of(&heap, "x").unwrap();
        assert_eq!(record.value(&heap.borrow()), TaggedValue::fixnum(1));
        drop(ns);
        collect_only(&mut heap.borrow_mut(), |_| {});

        let h = heap.borrow();
        let read_record = refused(|| {
            record.value(&h);
        });
        assert!(
            read_record.contains("has been freed"),
            "a freed record: {read_record}"
        );
        let read_cell = refused(|| {
            cell.value(&h);
        });
        assert!(
            read_cell.contains("has been freed"),
            "a freed cell: {read_cell}"
        );
    }
}

/// The namespace step (#834): every read or write of a namespace's binding
/// borrows the heap, shared for a read and mutably for a write, in every
/// build; a frame's own binding takes no borrow. The borrow covers the
/// binding's record and cell (#834), so what this pins is that it is taken
/// before anything is read or written. Run with `--release` too, where the
/// borrows must still be taken.
#[cfg(test)]
mod heap_step_tests {
    use super::*;
    use crate::heap::new_shared_heap;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    fn scopes(ids: &[usize]) -> ScopeSet {
        let mut set = ScopeSet::new();
        for id in ids {
            set.add_scope(crate::scope::ScopeId(*id));
        }
        set
    }

    /// A named access, run to see whether it panics.
    type Case<'a> = (&'static str, Box<dyn FnOnce() + 'a>);

    fn panics(f: impl FnOnce()) -> bool {
        catch_unwind(AssertUnwindSafe(f)).is_err()
    }

    /// What an access answered, which only its panic or its absence says
    /// anything about here.
    fn ignore<T>(_: T) {}

    /// The tree-walker's per-call binds take no borrow of the heap: with it
    /// borrowed mutably elsewhere, each still binds, and reads back as
    /// `define`'s binding would (#834).
    #[test]
    fn a_frames_binds_take_no_borrow() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let frame = Rc::new(Environment::child_frame(Rc::clone(&ns)));
        {
            let _held = heap.borrow_mut();
            frame.bind("plain", n(1));
            frame.bind_with_scopes("scoped", scopes(&[7]), n(2));
            frame.bind_with_scopes("unscoped", ScopeSet::new(), n(3));
            frame.bind_scoped_definition("both", scopes(&[8]), n(4));
        }
        assert_eq!(frame.get(&heap, "plain"), Some(n(1)));
        assert_eq!(frame.get(&heap, "unscoped"), Some(n(3)));
        assert_eq!(frame.get(&heap, "both"), Some(n(4)), "by name");
        assert_eq!(
            frame
                .get_with_scopes(&heap, "scoped", &scopes(&[7]))
                .unwrap(),
            Some(n(2))
        );
        assert_eq!(
            frame.get_with_scopes(&heap, "both", &scopes(&[8])).unwrap(),
            Some(n(4))
        );
    }

    #[test]
    fn every_namespace_hit_borrows_the_heap_and_a_frames_own_does_not() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "lib", n(1));
        let ns = Rc::new(Environment::with_heap(&heap));
        ns.define(&heap, "own", n(2));
        ns.define_with_scopes(&heap, "x", scopes(&[1]), n(3));
        ns.define_scoped_definition(&heap, "vis", scopes(&[2]), n(4));
        share(&heap, &ns, "imported", &library, "lib");
        let frame = Rc::new(Environment::child_frame(Rc::clone(&ns)));
        frame.define(&heap, "local", n(5));
        share(&heap, &frame, "frame-import", &library, "lib");
        // A host namespace is a namespace (#835): its own binding is read
        // and written at the step too.
        let host = Rc::new(Environment::host_namespace(Rc::clone(&ns)));
        host.define(&heap, "host-own", n(9));
        // Taken before any borrow: it reads the library at its step.
        let lib_cell = library.cell_of(&heap, "lib").unwrap();
        let own = ns.local_slot("own").unwrap();
        let local = frame.local_slot("local").unwrap();
        let host_own = host.local_slot("host-own").unwrap();

        // A read of a namespace's binding, under the heap borrowed mutably.
        {
            let held = heap.borrow_mut();
            let reads: [Case<'_>; 13] = [
                ("ns.get own", Box::new(|| ignore(ns.get(&heap, "own")))),
                (
                    "ns.get imported",
                    Box::new(|| ignore(ns.get(&heap, "imported"))),
                ),
                (
                    "frame.get, at the namespace",
                    Box::new(|| ignore(frame.get(&heap, "own"))),
                ),
                (
                    "frame.get of its import",
                    Box::new(|| ignore(frame.get(&heap, "frame-import"))),
                ),
                (
                    "ns.slot_value",
                    Box::new(|| ignore(ns.slot_value(&heap, own))),
                ),
                (
                    "ns.binding_location",
                    Box::new(|| ignore(ns.binding_location(&heap, "own"))),
                ),
                (
                    "ns.get_with_scopes",
                    Box::new(|| ignore(ns.get_with_scopes(&heap, "x", &scopes(&[1, 9])))),
                ),
                (
                    "ns.scoped_binding_of",
                    Box::new(|| ignore(ns.scoped_binding_of(&heap, "x", &scopes(&[1, 9])))),
                ),
                ("ns.bindings", Box::new(|| ignore(ns.bindings(&heap)))),
                (
                    "NamespaceView::get",
                    Box::new(|| ignore(crate::NamespaceView::of(&ns).get(&heap, "own"))),
                ),
                (
                    "ns.get of the visible scoped binding",
                    Box::new(|| ignore(ns.get(&heap, "vis"))),
                ),
                (
                    "host.get of its own",
                    Box::new(|| ignore(host.get(&heap, "host-own"))),
                ),
                (
                    "host.slot_value",
                    Box::new(|| ignore(host.slot_value(&heap, host_own))),
                ),
            ];
            for (what, read) in reads {
                assert!(panics(read), "{what} took no shared borrow");
            }
            drop(held);
        }

        // A write of a namespace's binding, under the heap borrowed shared.
        {
            let held = heap.borrow();
            let writes: [Case<'_>; 10] = [
                (
                    "ns.define over a name",
                    Box::new(|| ns.define(&heap, "own", n(20))),
                ),
                (
                    "ns.define of a fresh name",
                    Box::new(|| ns.define(&heap, "fresh", n(21))),
                ),
                ("ns.set", Box::new(|| ns.set(&heap, "own", n(22)).unwrap())),
                (
                    "ns.set_slot_value",
                    Box::new(|| ns.set_slot_value(&heap, own, n(23))),
                ),
                (
                    "ns.define_with_scopes",
                    Box::new(|| ns.define_with_scopes(&heap, "x", scopes(&[1]), n(24))),
                ),
                (
                    "ns.set_with_scopes",
                    Box::new(|| {
                        ns.set_with_scopes(&heap, "x", &scopes(&[1, 9]), n(25))
                            .unwrap()
                    }),
                ),
                (
                    "ns.import_cell re-pointing an import",
                    Box::new(|| ns.import_cell(&heap, "imported", lib_cell)),
                ),
                (
                    "frame.set of its import",
                    Box::new(|| frame.set(&heap, "frame-import", n(26)).unwrap()),
                ),
                (
                    // Not unwrapped: a `set` that missed the binding answers
                    // `Err`, and an unwrap's panic would pass for the
                    // borrow's.
                    "ns.set of the visible scoped binding",
                    Box::new(|| ignore(ns.set(&heap, "vis", n(27)))),
                ),
                (
                    "host.define of a fresh name",
                    Box::new(|| host.define(&heap, "host-fresh", n(28))),
                ),
            ];
            for (what, write) in writes {
                assert!(panics(write), "{what} took no mutable borrow");
            }
            drop(held);
        }

        // Each step came before anything was written.
        assert_eq!(ns.get(&heap, "own"), Some(n(2)));
        assert_eq!(ns.get(&heap, "imported"), Some(n(1)));
        assert_eq!(library.get(&heap, "lib"), Some(n(1)));
        assert_eq!(
            ns.get_with_scopes(&heap, "x", &scopes(&[1, 9])).unwrap(),
            Some(n(3))
        );
        assert_eq!(ns.get(&heap, "vis"), Some(n(4)));
        assert_eq!(ns.local_slot("fresh"), None);
        assert_eq!(host.get(&heap, "host-own"), Some(n(9)));
        assert_eq!(host.local_slot("host-fresh"), None);

        // A frame's own binding, under the heap borrowed mutably: no borrow.
        // Nor does installing a frame's import, which allocates nothing
        // (#834, ruling D5/D6).
        let held = heap.borrow_mut();
        assert_eq!(frame.get(&heap, "local"), Some(n(5)));
        frame.define(&heap, "frame-fresh", n(6));
        frame.set(&heap, "local", n(7)).unwrap();
        frame.define_with_scopes(&heap, "y", scopes(&[3]), n(8));
        assert_eq!(frame.slot_value(&heap, local), n(7));
        frame.import_cell(&heap, "frame-import-2", lib_cell);
        drop(held);
        assert_eq!(frame.get(&heap, "frame-fresh"), Some(n(6)));
        assert_eq!(frame.get(&heap, "frame-import-2"), Some(n(1)));
        assert_eq!(
            frame.get_with_scopes(&heap, "y", &scopes(&[3])).unwrap(),
            Some(n(8))
        );
    }

    /// The step's borrow is checked against the environment's heap: a
    /// namespace read with another heap's `RefCell` is refused in a debug
    /// build.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "another heap")]
    fn a_namespace_step_refuses_another_heaps_borrow() {
        let heap = new_shared_heap();
        let other = new_shared_heap();
        let ns = Environment::with_heap(&heap);
        ns.define(&heap, "x", n(1));
        let _ = ns.get(&other, "x");
    }
}
