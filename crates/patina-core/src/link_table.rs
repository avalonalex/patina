//! A VM code unit's global operands (#836; `PRD/GC_PRD.md` §11.6).
//!
//! The VM's compiler (pass 5) gives each distinct global spelling a unit
//! names an index, a [`LinkIdx`], in the order it first emits one (and each
//! linked operand an index of its own, under **Pinned entries** below), and the
//! instructions that read, write or define a global, or call a primitive
//! through one, carry that index in place of the name. The spellings sit in
//! the unit's [`LinkTable`], one per unit, shared by every member of the unit
//! through one `Rc`. Anything that needs an operand's name reads it there:
//! a definition, the cold read, the errors, the disassembler and the tracer.
//!
//! Beside each spelling the table has an entry for the binding record the
//! operand names, which `VmState::load_unit` links in the namespace the unit
//! was compiled in, before any read goes through it
//! ([`LinkTable::link_in`]): the namespace's own record, a host namespace's
//! read-through record, a placeholder for a name the namespace does not
//! bind yet (`Environment::link_record`), or the heap's by-name record for a
//! name it reaches by a visible scoped definition. A table the
//! VM compiles and never loads (the disassembler's) stays unlinked, its
//! entries `UNBOUND`, an immediate, but for its pinned entries, and serves
//! its names alone.
//!
//! A linked table is read through [`LinkTable::get`], two loads and a test
//! for `UNBOUND`, which answers every own and imported variable; a
//! placeholder, a read-through record, the by-name record and a keyword's
//! (#1624) answer `UNBOUND` there and are read by [`LinkTable::read_cold`],
//! which reads a read-through record's parent and otherwise the name, as
//! `Environment::get` does. A store resolves its cell the same way
//! ([`LinkTable::assignee`]), and a definition goes by name in the table's
//! namespace. So the VM's reads and writes of a global key on the binding a
//! unit linked, never on the spelling or on the frame that runs it.
//!
//! **Pinned entries** (#837). An operand the desugarer linked, an
//! early-bound template reference, names the record it linked, not a
//! spelling to look up: pass 5 gives it an entry of its own, keyed by the
//! record (two operands of one spelling, one linked and one not, get two
//! entries, and so two entries may share a spelling), and makes the table
//! with that entry already holding the record's word
//! ([`LinkTable::with_links`]). Such an entry is pinned: [`LinkTable::link_in`]
//! leaves it alone, and the cold paths never read or write it by name
//! ([`LinkTable::read_cold`], [`LinkTable::assignee`], the VM's
//! `store_global_cold`), since its spelling in the use site's namespace may
//! be another binding (#438). Its spelling serves messages, the disassembler
//! and the tracer. A pinned record is a namespace's slot or scoped entry
//! record, which a definition or an import re-points in place and never
//! replaces, so the linked read finds a binding there; or, where the macro
//! environment's walk ends at a frame's import, a fresh record over the
//! import's cell (E1's fallback, `Environment::early_link`), in no slot and
//! re-pointed by nothing, which reads that cell. A name that a library's macro
//! wrote and the library does not bind has a record over a cell of its own that
//! holds `UNBOUND` for good (`Cx::unbound_link`, #1598): the linked read and
//! the cold paths say that it is unbound.
//!
//! The table is traced from its unit's code descriptors, which hold it
//! (their code store entries, #943, #1055), once a collection however many of them
//! marking reaches, and never from a code store; with it the records,
//! placeholders and weak read-through records it links and the namespace it
//! holds: a placeholder lives exactly as long as code that links it can run. A pinned entry is an
//! entry like the rest, so once the unit is loaded the trace keeps its
//! record, its cell and the value; before that nothing traces the table,
//! and its form's literal pool roots the record (#869), which a reader of an
//! unloaded table keeps alive while it reads.

use std::cell::{Cell, OnceCell};
use std::rc::Rc;

use crate::Trace;
use crate::ValueSlot;
use crate::binding_record::{BindingCell, BindingLink, Record};
use crate::census::Site;
use crate::environment::{Environment, RC_COUNTS};
use crate::heap::account::CodeCharge;
use crate::heap::{Heap, HeapCell};
use crate::tagged_value::TaggedValue;

/// An index into a unit's [`LinkTable`]: the global operand of `LoadGlobal`,
/// `StoreGlobal`, `Define`, `CallPrimitive` and the 20 inline opcodes.
pub type LinkIdx = u32;

/// A code unit's global spellings, by [`LinkIdx`]: made by the VM's pass 5
/// for the unit it compiles, and held by every member of the unit through
/// one `Rc`; and, once linked in a namespace ([`LinkTable::link_in`]), the
/// binding record each operand names there.
///
/// Its derived trace marks each linked entry, as a slot is marked, and so
/// keeps the record, its cell and the value, and a placeholder or a weak
/// read-through record that nothing else marks (#836): that is what makes
/// one live. It also shows the collector the namespace the table was linked
/// in, which the unit's code reads through it. A unit's code descriptors
/// hold its table and the marker traces it from them, once a collection,
/// while a marked closure, a frame, the dispatch loop's running code or a
/// constant of another member names one of them (#943); the code store
/// never does.
#[derive(Debug, Trace)]
pub struct LinkTable {
    /// Each operand's record word, home (a′), once linked: one of the
    /// namespace's own (in a slot, flags 0, its own or an import's), a host
    /// namespace's read-through record `(unbound . parent)`, a placeholder
    /// `(cell . PLACEHOLDER)` over `(UNBOUND . owner)`, or, for a name the
    /// namespace reaches by a visible scoped definition, which is read by
    /// name, the heap's by-name record `(cell . BY_NAME)` over a free cell
    /// holding `UNBOUND`. `UNBOUND` until linked, but for a
    /// pinned entry (#837), which holds from the table's making the record
    /// an early or a relinked link names: a namespace's slot or scoped
    /// entry record, E1's fresh record over a frame's import's cell, a
    /// relink's snapshot record of a frame's keyword, or the record of a name
    /// its library does not bind (#1598). Slots, so the
    /// collector is shown each where it lives (#682, 5a.12a).
    entries: Box<[ValueSlot]>,
    /// The spellings, in the order pass 5 first emitted an operand naming
    /// each: once each, but for a pinned entry, which may share its
    /// spelling with another entry.
    names: Box<[Rc<str>]>,
    /// The entries pass 5 linked itself (#837), ascending: preset with
    /// their records by [`LinkTable::with_links`], skipped by
    /// [`LinkTable::link_in`], and never read or written by name. Empty for
    /// nearly every unit.
    #[trace(skip, reason = "indices into `entries`, which are traced")]
    pinned: Box<[LinkIdx]>,
    /// The namespace the table was linked in (#836's question 3 (i)), set
    /// by the first [`LinkTable::link_in`]: the unit's edge to it, reached
    /// only through a traced table, so the namespace lives while code that
    /// reads its records can run. Unset, and tracing nothing, until linked.
    namespace: OnceCell<Rc<Environment>>,
    /// The `env_id` of the namespace the unit was compiled in, set by the
    /// VM's compile pipeline, or 0 for code compiled with none (ids start
    /// at 1): [`LinkTable::link_in`] refuses, in a debug build, a link in
    /// any other namespace, since pass 5 resolved the unit's primitive
    /// calls and macro-introduced names in that one. An id, so that the
    /// table holds no namespace before it is linked.
    #[trace(skip, reason = "an environment id, for a debug check")]
    compiled_in: Cell<u64>,
    /// What the unit's members share, charged as external bytes from the
    /// unit's load ([`LinkTable::charge_unit`]) until its last descriptor's
    /// entry lets the table go (#1354).
    #[trace(skip, reason = "a byte count")]
    charge: OnceCell<CodeCharge>,
}

impl LinkTable {
    /// The table of a unit whose operands name `names`, operand `k` naming
    /// `names[k]`, its entries unlinked.
    pub fn new(names: Box<[Rc<str>]>) -> Self {
        let entries = names
            .iter()
            .map(|_| ValueSlot::new(TaggedValue::UNBOUND))
            .collect();
        LinkTable {
            entries,
            names,
            pinned: Box::default(),
            namespace: OnceCell::new(),
            compiled_in: Cell::new(0),
            charge: OnceCell::new(),
        }
    }

    /// Charge what the members of the unit share as external bytes, once a
    /// unit, as it is loaded: this table, and `beside`, what the VM's bodies
    /// share of their own (#1354). The spellings are not counted, which the
    /// symbol table and the source share, as a frame's are not.
    pub fn charge_unit(&self, heap: &Heap, beside: usize) {
        let own = RC_COUNTS
            + size_of::<LinkTable>()
            + size_of_val(&*self.entries)
            + size_of_val(&*self.names)
            + size_of_val(&*self.pinned);
        let charged = self.charge.set(CodeCharge::new(heap, own + beside));
        debug_assert!(charged.is_ok(), "a unit loaded twice");
    }

    /// The table of a unit whose operand `k` names `names[k]`, where
    /// `links[k]`, when set, is the record pass 5 linked for it (#837): that
    /// entry is pinned, and holds the record's word from now on; the rest
    /// are unlinked, as [`LinkTable::new`]'s.
    ///
    /// The records are rooted by the compilation's literal pool until the
    /// unit is loaded, and by this table's trace from then on. Running code
    /// reads a table only once `load_unit` has linked it; anything else that
    /// reads an unloaded table's entries (a test, through
    /// [`LinkTable::get`]) keeps the pool alive while it does, since nothing
    /// else roots a pinned record then.
    pub fn with_links(names: Box<[Rc<str>]>, links: &[Option<BindingLink>]) -> Self {
        assert_eq!(names.len(), links.len(), "a link per operand, or none");
        let mut table = LinkTable::new(names);
        let mut pinned = Vec::new();
        for (k, link) in links.iter().enumerate() {
            if let Some(link) = link {
                table.entries[k].set(link.record().word());
                pinned.push(LinkIdx::try_from(k).expect("pass 5 indexes every operand"));
            }
        }
        table.pinned = pinned.into_boxed_slice();
        table
    }

    /// Whether operand `k` is a pinned entry (#837): for `link_in` and the
    /// cold paths, never the linked read.
    #[inline]
    pub fn is_pinned(&self, k: LinkIdx) -> bool {
        !self.pinned.is_empty() && self.pinned.binary_search(&k).is_ok()
    }

    /// The pinned entries, ascending (#837): for the disassembler and the
    /// tracer, which mark them.
    #[inline]
    pub fn pinned(&self) -> &[LinkIdx] {
        &self.pinned
    }

    /// Record that the unit was compiled in the namespace numbered `env_id`,
    /// which [`LinkTable::link_in`] checks in a debug build.
    pub fn set_compiled_in(&self, env_id: u64) {
        self.compiled_in.set(env_id);
    }

    /// A table with no names, for code with no global operand: the runtime's
    /// stubs and code built by hand.
    pub fn empty() -> Rc<Self> {
        Rc::new(LinkTable::new(Box::default()))
    }

    /// Every spelling, by index.
    #[inline]
    pub fn names(&self) -> &[Rc<str>] {
        &self.names
    }

    /// The spelling operand `k` names. Panics if the table has no entry `k`,
    /// which pass 5 never emits.
    #[inline]
    pub fn name(&self, k: LinkIdx) -> &Rc<str> {
        &self.names[k as usize]
    }

    /// Link the table in `namespace` (#836): each entry becomes the record
    /// `namespace` links for its name (`Environment::link_record`), made
    /// there the first time and the same one after, or for a name read by
    /// name the heap's by-name record (`Heap::by_name_record`), so that
    /// once linked every entry is a record. A placeholder or a weak
    /// read-through record it links lives while this table is traced, and
    /// so does `namespace`, which the table holds from now on. Linking twice
    /// links the same records. Under a borrow of `heap` for each name, and
    /// one more for the by-name record the first time a table needs it.
    ///
    /// A table is linked in one namespace: the first link sets it, and a
    /// later link in another relinks against the first, so that the table
    /// never names one namespace's records while it holds another; a debug
    /// build then refuses it. Refused after the relink, so that the relink a
    /// release build relies on runs, and is tested, in every build. A debug
    /// build refuses at once, before anything links, a namespace other than
    /// the one the unit was compiled in ([`LinkTable::set_compiled_in`]).
    ///
    /// A pinned entry (#837) is left as [`LinkTable::with_links`] made it,
    /// on the first link and on a relink. A debug or `gc-check` build checks
    /// here, where the table first becomes readable, under `load_unit`'s
    /// window, that each pinned record is one an early or a relinked link
    /// names — a namespace's slot or scoped entry record, E1's fresh record
    /// over a frame's import's cell, a relink's snapshot record of a
    /// frame's keyword, or the record of a name its library does not bind
    /// (`Cx::unbound_link`) — and not a placeholder, a read-through record
    /// or the by-name record: the linked read finds
    /// `UNBOUND` through those, and the cold paths refuse a pinned entry,
    /// so it would answer unbound for good instead of following an
    /// adoption.
    pub fn link_in(&self, heap: &HeapCell, namespace: &Rc<Environment>) {
        debug_assert!(
            namespace.is_namespace(),
            "a unit is compiled and linked in a namespace, never a frame (#853, #854)"
        );
        debug_assert!(
            self.compiled_in.get() == 0 || self.compiled_in.get() == namespace.env_id(),
            "a unit is linked in the namespace it was compiled in (#836)"
        );
        if crate::heap::GC_CHECK {
            self.check_pinned(&heap.borrow());
        }
        let linked = self.namespace.get_or_init(|| Rc::clone(namespace));
        let mut by_name = None;
        for (k, (entry, name)) in self.entries.iter().zip(self.names.iter()).enumerate() {
            if self.is_pinned(k as LinkIdx) {
                continue;
            }
            let word = match linked.link_record(heap, name) {
                Some(record) => record.word(),
                None => *by_name.get_or_insert_with(|| heap.borrow().by_name_record()),
            };
            entry.set(word);
        }
        debug_assert!(
            Rc::ptr_eq(linked, namespace),
            "a unit's table is linked in one namespace (#836)"
        );
    }

    /// A check build's refusal of a pinned record of a kind no early or
    /// relinked link names (#837): see [`LinkTable::link_in`].
    fn check_pinned(&self, heap: &Heap) {
        for &k in self.pinned.iter() {
            let record = Record::from_word(self.entries[k as usize].get());
            if record.refused_as_a_link(heap).is_some() {
                pinned_record_of_the_wrong_kind(&self.names[k as usize]);
            }
        }
    }

    /// The namespace the table was linked in, or `None` before it is: the
    /// one a `Define` defines in and a cold read reads by name.
    #[inline]
    pub fn namespace(&self) -> Option<&Rc<Environment>> {
        self.namespace.get()
    }

    /// What operand `k` names in a linked table, read through its record:
    /// `link[k] → record → cell → value`, two loads and a test, with `heap`
    /// borrowed (#836). `None` where that cell holds `UNBOUND`: a
    /// placeholder, a host namespace's read-through record, whose own cell
    /// names no binding, the by-name record, and the record of a name that is a
    /// keyword (#1624), each of which [`LinkTable::read_cold`] reads. Every
    /// variable of the namespace's own and every import of one answers here.
    /// `UNBOUND` is never a program's value,
    /// so the test cannot take a binding for a miss.
    ///
    /// The table must be linked: an unlinked entry is no record.
    #[inline(always)]
    pub fn get(&self, heap: &Heap, k: LinkIdx) -> Option<TaggedValue> {
        let record = Record::from_word(self.entries[k as usize].get());
        let value = record.held_cell(heap).variable(heap);
        (value != TaggedValue::UNBOUND).then_some(value)
    }

    /// What operand `k` names where [`LinkTable::get`] answered `None`, as
    /// `Environment::get` would read its name in the namespace the table
    /// was linked in (#836): a host namespace's read-through record answers
    /// its parent's binding, unless the host now reaches the name by a
    /// visible scoped definition of its own, which `get` finds first (a
    /// shape `insert_scoped_record` refuses in a debug build, #835, #836,
    /// so the test serves a release build's raw call alone); a placeholder,
    /// the by-name record, a read-through record over a parent's
    /// placeholder and a parent's binding that holds `UNBOUND` are read by
    /// name, so a scoped definition, or a binding a route made without
    /// adopting the record, is seen. `None` is unbound,
    /// and is not remembered: the next read asks again.
    ///
    /// A name that is a keyword comes here too (#1624): its cell has no value,
    /// and this answers the keyword, which the caller reports and never takes
    /// for a value.
    ///
    /// A pinned entry (#837) is never read by name here, since its spelling in
    /// the namespace may be another binding than the one it links: `None`, or
    /// its own binding's keyword.
    ///
    /// In a check build, a placeholder read here is asserted to be still
    /// its namespace's store's entry for the name: a running unit's table is
    /// traced from its descriptors (#943), so the pass at the sweep's start
    /// keeps the placeholders it links, and only an adoption, which clears
    /// the flag, takes one out of the store.
    ///
    /// Inlined into its caller, which keeps it out of line: the VM's
    /// `load_global_cold`, `#[cold]` and never inlined, so that a host
    /// namespace's read of a parent's binding, which comes here every time,
    /// pays one call's frame and not two.
    #[inline(always)]
    pub fn read_cold(&self, heap: &HeapCell, k: LinkIdx) -> Option<TaggedValue> {
        if self.is_pinned(k) {
            let heap = heap.borrow();
            let record = Record::from_word(self.entries[k as usize].get());
            return BindingLink::new(record).bound(&heap);
        }
        let ns = self.namespace.get()?;
        let name = &self.names[k as usize];
        {
            let heap = heap.borrow();
            let record = Record::from_word(self.entries[k as usize].get());
            if crate::heap::GC_CHECK
                && record.is_placeholder(&heap)
                && ns.held_placeholder(name) != Some(record)
            {
                linked_placeholder_out_of_its_store(name);
            }
            if let Some(parent) = record.parent_record(&heap)
                && !ns.read_by_name(name)
            {
                let value = parent.value(&heap);
                if value != TaggedValue::UNBOUND {
                    return Some(value);
                }
            }
        }
        ns.get(heap, name)
    }

    /// The cell a store to operand `k` writes, and what it holds now, with
    /// `heap` borrowed (#836): the record's own cell, its own or an
    /// import's, when it holds a binding; for a host namespace's
    /// read-through record over a bound parent, while the host reaches the
    /// name by no visible scoped definition of its own, the parent's
    /// cell ([`Record::resolved_cell`]), as `Environment::set`
    /// writes it. `None` for every other case, a placeholder, the by-name
    /// record and a read-through record over a parent's placeholder among
    /// them, which a store resolves by name. Never a cell that holds
    /// `UNBOUND`, so a store never binds a placeholder's cell or a host's
    /// `unbound` cell, nor a keyword's (#1624). A pinned entry (#837) answers
    /// its record's cell, or `None` where that holds `UNBOUND`, never a cell
    /// found by name.
    #[inline(always)]
    pub fn assignee(&self, heap: &Heap, k: LinkIdx) -> Option<(Assignee, TaggedValue)> {
        let record = Record::from_word(self.entries[k as usize].get());
        let cell = record.held_cell(heap);
        let old = cell.variable(heap);
        if old != TaggedValue::UNBOUND {
            return Some((Assignee(cell), old));
        }
        self.assignee_cold(heap, k)
    }

    /// [`LinkTable::assignee`] for a record whose own cell holds `UNBOUND`.
    #[cold]
    #[inline(never)]
    fn assignee_cold(&self, heap: &Heap, k: LinkIdx) -> Option<(Assignee, TaggedValue)> {
        if self.is_pinned(k) {
            return None;
        }
        let record = Record::from_word(self.entries[k as usize].get());
        record.parent_record(heap)?;
        let ns = self.namespace.get()?;
        if ns.read_by_name(&self.names[k as usize]) {
            return None;
        }
        let cell = record.resolved_cell(heap);
        let old = cell.variable(heap);
        (old != TaggedValue::UNBOUND).then_some((Assignee(cell), old))
    }

    /// Store `value` into the cell [`LinkTable::assignee`] resolved, logged
    /// as a store through a namespace's slot (`Site::EnvSetSlot`), as
    /// `Environment::set` logs the same assignment by name.
    #[inline(always)]
    pub fn assign(heap: &Heap, to: Assignee, value: TaggedValue) {
        to.0.store(heap, value, Site::EnvSetSlot);
    }

    /// Operand `k`'s entry: a record's word once linked, else `UNBOUND`. A
    /// linked table keeps it, so compiled code may hold it (#1441).
    pub fn entry(&self, k: LinkIdx) -> TaggedValue {
        self.entries[k as usize].get()
    }

    /// What tells the binding of operand `k` from any other, as the log of the
    /// code has it ([`crate::code_log`]).
    pub(crate) fn binding(&self, heap: &Heap, k: LinkIdx) -> String {
        let record = Record::from_word(self.entries[k as usize].get());
        if record.is_by_name(heap) {
            "byname".to_string()
        } else if record.refused_as_a_link(heap).is_some() {
            format!("?{:x}", record.key())
        } else {
            let cell = record.held_cell(heap);
            let unbound = if cell.value(heap) == TaggedValue::UNBOUND {
                "!"
            } else {
                ""
            };
            format!("{unbound}{:x}", cell.key())
        }
    }
}

/// The cell a linked store writes (#836): made only by
/// [`LinkTable::assignee`], and handed back to [`LinkTable::assign`], so
/// that a store through a link table writes no other cell.
#[derive(Clone, Copy, Debug)]
pub struct Assignee(BindingCell);

/// A check build's failure: a pinned entry holds a placeholder, a
/// read-through record or the by-name record, none of which an early or a
/// relinked link names (#837).
#[cold]
#[inline(never)]
fn pinned_record_of_the_wrong_kind(name: &str) -> ! {
    panic!(
        "a pinned link-table entry for {name:?} holds a placeholder, a read-through record \
         or the by-name record, which no early or relinked link names (#837)"
    );
}

/// A check build's failure: a placeholder a link table reads is no longer
/// its namespace's store's entry for its name, which only a pass that
/// dropped a placeholder a traced table links would leave (#836).
#[cold]
#[inline(never)]
fn linked_placeholder_out_of_its_store(name: &str) -> ! {
    panic!(
        "a linked placeholder for {name:?} is no longer its namespace's store's entry: \
         the sweep's pass dropped a placeholder a traced link table links (#836)"
    );
}

#[cfg(test)]
mod tests {
    use super::LinkTable;
    use crate::ValueSlot;
    use crate::binding_record::{BY_NAME, BindingCell, BindingLink, PLACEHOLDER, Record};
    use crate::environment::{Environment, RC_COUNTS};
    use crate::heap::new_shared_heap;
    use crate::heap::sentinels::Sentinels;
    use crate::heap::trace::Trace as _;
    use crate::heap::trace_sentinels::collect_only;
    use crate::scope::{ScopeId, ScopeSet};
    use crate::tagged_value::TaggedValue;
    use std::cell::{Cell, OnceCell};
    use std::rc::Rc;

    /// An unlinked table over `names`, as pass 5 makes one.
    fn table(names: &[&str]) -> LinkTable {
        LinkTable::new(names.iter().map(|&name| Rc::from(name)).collect())
    }

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    /// The message of a panic `catch_unwind` caught.
    fn panic_message(panic: &(dyn std::any::Any + Send)) -> Option<&str> {
        (panic.downcast_ref::<&str>().copied())
            .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
    }

    #[test]
    fn an_operand_names_its_entry() {
        let names: Vec<Rc<str>> = vec!["car".into(), "x".into()];
        let table = LinkTable::new(names.into_boxed_slice());
        assert_eq!((&**table.name(0), &**table.name(1)), ("car", "x"));
        assert_eq!(table.names().len(), 2);
        assert_eq!(
            (table.entry(0), table.entry(1)),
            (TaggedValue::UNBOUND, TaggedValue::UNBOUND),
            "unlinked"
        );
        assert!(LinkTable::empty().names().is_empty());
    }

    /// Linked in a parentless namespace (#836), an operand naming a binding
    /// gets the namespace's record, and one naming a name it does not bind a
    /// placeholder: a flagged record over a cell of the namespace's own
    /// holding `UNBOUND`, in its store and in no slot. One per name, however
    /// many tables link it, counted a record and a cell in the heap's sums
    /// by the store, which charges itself; the namespace counts and charges
    /// none of it.
    #[test]
    fn link_in_links_an_own_record_and_one_placeholder_per_name() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        ns.define(&heap, "x", TaggedValue::fixnum(1));
        let counts =
            |heap: &crate::Heap| (heap.binding_records(), heap.cells(), heap.external_bytes());
        let (records, cells, external) = counts(&heap.borrow());
        let (counted, charged) = (ns.counted(), ns.charged_bytes());

        let first = table(&["later", "x"]);
        first.link_in(&heap, &ns);
        assert_eq!(
            first.entry(1),
            ns.local_record("x").unwrap().word(),
            "x's own record"
        );
        let later = first.entry(0);
        {
            let h = heap.borrow();
            assert_eq!(
                h.record_flags(later),
                TaggedValue::fixnum(PLACEHOLDER),
                "flagged"
            );
            let cell = Record::from_word(later).cell(&h);
            assert_eq!(cell.value(&h), TaggedValue::UNBOUND);
            assert!(cell.owned_by(&h, ns.env_id()), "a cell of its own");
            assert!(h.placeholder_list().holds(ns.env_id()), "listed");
        }
        let store = ns.weak_entries().expect("the placeholder's store");
        assert_eq!(store.get("later").map(Record::word), Some(later));

        let second = table(&["later"]);
        second.link_in(&heap, &ns);
        first.link_in(&heap, &ns);
        assert_eq!(second.entry(0), later, "the same placeholder");
        assert_eq!(first.entry(0), later, "linked again, the same");
        let (now_records, now_cells, now_external) = counts(&heap.borrow());
        assert_eq!(
            (now_records, now_cells),
            (records + 1, cells + 1),
            "one record and one cell, once"
        );
        assert_eq!(store.counted(), (1, 1), "counted by the store");
        assert_eq!(store.recount(&heap.borrow()), store.counted());
        assert_eq!(ns.counted(), counted, "the namespace counts none of it");
        assert_eq!(ns.charged_bytes(), charged, "nor charges it");
        assert!(store.charged() > 0);
        assert_eq!(
            now_external - external,
            store.charged(),
            "the store charges itself"
        );

        assert_eq!(ns.local_slot("later"), None, "in no slot");
        assert_eq!(ns.local_record("later"), None);
        assert_eq!(ns.get(&heap, "later"), None);
        assert!(!ns.local_names(&heap).iter().any(|name| name == "later"));
    }

    /// A placeholder is held under the name of the table that first links
    /// it, in that table's own `Rc`, shared (#836): linking copies no
    /// spelling, though a unit links a placeholder for each top-level name
    /// it is about to define. A later table's `Rc` for the same name finds
    /// the placeholder and is not held. So too in a host namespace: the
    /// parent's placeholder and the host's weak read-through record over it
    /// are both held under the linking table's `Rc`.
    #[test]
    fn link_in_holds_a_placeholder_under_the_table_s_own_name() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let first = table(&["later"]);
        first.link_in(&heap, &ns);
        let held = |ns: &Environment, name: &str| {
            let store = ns.weak_entries().expect("a store");
            store.get_key_value(name).expect("held").0
        };
        assert!(
            Rc::ptr_eq(&held(&ns, "later"), first.name(0)),
            "the linking table's own Rc, not a copy of the spelling"
        );
        let second = table(&["later"]);
        second.link_in(&heap, &ns);
        assert_eq!(second.entry(0), first.entry(0), "the same placeholder");
        assert!(
            Rc::ptr_eq(&held(&ns, "later"), first.name(0)),
            "still under the first table's"
        );

        let host = Rc::new(Environment::host_namespace(Rc::clone(&ns)));
        let hosted = table(&["nowhere"]);
        hosted.link_in(&heap, &host);
        assert!(
            Rc::ptr_eq(&held(&ns, "nowhere"), hosted.name(0)),
            "the parent's placeholder"
        );
        assert!(
            Rc::ptr_eq(&held(&host, "nowhere"), hosted.name(0)),
            "the host's weak read-through record over it"
        );
    }

    /// A name a namespace reaches by a visible scoped definition of its own
    /// (the name-only view of a scoped definition, which on a VM heap only
    /// the raw `Environment::define_scoped_definition` makes) is read by
    /// name (#836): its entry is the heap's by-name record, a record flagged
    /// `BY_NAME` over a cell holding `UNBOUND`, made once and the same word
    /// for every name and every table after, and counted nowhere. Linking
    /// it makes no store and no placeholder; the linked read finds
    /// `UNBOUND` and the cold read reads the name, afresh each time, so a
    /// later visible definition of the name is seen.
    #[test]
    fn link_in_links_the_by_name_record_for_a_visible_scoped_definition_and_makes_no_placeholder() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let at = |id| ScopeSet::from_iter([ScopeId(id)]);
        ns.define_scoped_definition(&heap, "visible", at(1), n(100));
        ns.define_scoped_definition(&heap, "other", at(1), n(1));
        let counts = |heap: &crate::Heap| (heap.binding_records(), heap.cells());
        let before = counts(&heap.borrow());

        let linked = table(&["visible"]);
        linked.link_in(&heap, &ns);
        let word = linked.entry(0);
        assert!(Record::is_record(word), "a record, not `UNBOUND`");
        {
            let h = heap.borrow();
            assert_eq!(h.record_flags(word), n(BY_NAME), "flagged by-name");
            assert_eq!(h.cell_value(h.record_cell(word)), TaggedValue::UNBOUND);
        }
        let second = table(&["other", "visible"]);
        second.link_in(&heap, &ns);
        linked.link_in(&heap, &ns);
        assert_eq!(
            (second.entry(0), second.entry(1), linked.entry(0)),
            (word, word, word),
            "one record for every name, table and link"
        );
        assert_eq!(heap.borrow().by_name_record(), word, "the heap's");
        assert!(ns.weak_entries().is_none(), "no store");
        assert!(!heap.borrow().placeholder_list().holds(ns.env_id()));
        assert_eq!(counts(&heap.borrow()), before, "counted nowhere");

        assert_eq!(linked.get(&heap.borrow(), 0), None, "unbound by the link");
        assert_eq!(linked.read_cold(&heap, 0), Some(n(100)), "read by name");
        ns.define_scoped_definition(&heap, "visible", at(2), n(200));
        assert_eq!(linked.get(&heap.borrow(), 0), None);
        assert_eq!(
            linked.read_cold(&heap, 0),
            Some(n(200)),
            "afresh: the newest visible definition"
        );
        assert_eq!(ns.get(&heap, "visible"), Some(n(200)));
    }

    /// The linked read (#836): `get` answers every binding of the
    /// namespace's own and every import, the exporter's value as it is now,
    /// and `None` for a placeholder, which the cold read reads by name; a
    /// define adopts the placeholder, keeping its word, and `get` answers
    /// it from then on.
    #[test]
    fn get_answers_an_own_or_imported_binding_and_an_adopted_placeholder() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "count", n(7));
        let ns = Rc::new(Environment::with_heap(&heap));
        ns.define(&heap, "own", n(1));
        let count = library.cell_of(&heap, "count").expect("count's cell");
        ns.import_cell(&heap, "imported", count);
        let linked = table(&["own", "imported", "later"]);
        linked.link_in(&heap, &ns);
        let get = |k| linked.get(&heap.borrow(), k);

        assert_eq!(get(0), Some(n(1)), "its own");
        assert_eq!(get(1), Some(n(7)), "the exporter's");
        assert_eq!(get(2), None, "a placeholder");
        assert_eq!(linked.read_cold(&heap, 0), Some(n(1)));
        assert_eq!(linked.read_cold(&heap, 2), None, "unbound");
        library.define(&heap, "count", n(8));
        assert_eq!(get(1), Some(n(8)), "the exporter's value now");

        let placeholder = linked.entry(2);
        ns.define(&heap, "later", n(5));
        assert_eq!(linked.entry(2), placeholder, "adopted, the same word");
        assert_eq!(get(2), Some(n(5)));
        assert_eq!(linked.read_cold(&heap, 2), Some(n(5)));
    }

    /// The cold read through a host namespace's read-through records (#835,
    /// #836). A strong one, over the parent's binding, answers `None` to
    /// `get`, since its own cell names no binding, and the parent's value,
    /// as it is now, to `read_cold`. A weak one, over the parent's
    /// placeholder, answers `None` to both until the parent defines the
    /// name, and then the parent's value to `read_cold` alone: the parent's
    /// define adopts its placeholder, not the host's record.
    #[test]
    fn read_cold_reads_a_read_through_record_s_parent() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        global.define(&heap, "x", n(1));
        let host = Rc::new(Environment::host_namespace(Rc::clone(&global)));
        let linked = table(&["x", "y"]);
        linked.link_in(&heap, &host);
        let get = |k| linked.get(&heap.borrow(), k);

        assert_eq!(get(0), None, "a strong child's own cell names no binding");
        assert_eq!(linked.read_cold(&heap, 0), Some(n(1)), "the parent's");
        global.define(&heap, "x", n(2));
        assert_eq!(linked.read_cold(&heap, 0), Some(n(2)), "as it is now");

        assert_eq!(get(1), None, "a weak child");
        assert_eq!(linked.read_cold(&heap, 1), None, "over a placeholder");
        global.define(&heap, "y", n(9));
        assert_eq!(get(1), None, "the parent adopted its own placeholder");
        assert_eq!(linked.read_cold(&heap, 1), Some(n(9)), "read through it");
    }

    /// The cell a linked store writes (#836): an own record's cell; an
    /// import's, the exporter's, so the exporter sees the store; for a
    /// host's read-through record over a bound parent, the parent's cell,
    /// while the host's own cell, which every read-through record of the
    /// host shares, still holds `UNBOUND`, so another name the host reads
    /// through is still unbound by its link; and none for a placeholder,
    /// which a store writes by name.
    #[test]
    fn assignee_resolves_the_cell_a_store_writes() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "count", n(7));
        let ns = Rc::new(Environment::with_heap(&heap));
        ns.define(&heap, "own", n(1));
        let count = library.cell_of(&heap, "count").expect("count's cell");
        ns.import_cell(&heap, "imported", count);
        let linked = table(&["own", "imported", "later"]);
        linked.link_in(&heap, &ns);
        let store = |table: &LinkTable, k, value| {
            let (to, old) = table.assignee(&heap.borrow(), k).expect("a cell");
            LinkTable::assign(&heap.borrow_mut(), to, value);
            old
        };

        assert_eq!(store(&linked, 0, n(2)), n(1), "its old value");
        assert_eq!(ns.get(&heap, "own"), Some(n(2)));
        assert_eq!(store(&linked, 1, n(8)), n(7));
        assert_eq!(
            library.get(&heap, "count"),
            Some(n(8)),
            "the exporter sees it"
        );
        assert!(
            linked.assignee(&heap.borrow(), 2).is_none(),
            "a placeholder"
        );
        assert_eq!(linked.read_cold(&heap, 2), None, "left unbound");

        let global = Rc::new(Environment::with_heap(&heap));
        global.define(&heap, "x", n(1));
        global.define(&heap, "z", n(4));
        let host = Rc::new(Environment::host_namespace(Rc::clone(&global)));
        let hosted = table(&["x", "z", "w"]);
        hosted.link_in(&heap, &host);
        assert_eq!(store(&hosted, 0, n(3)), n(1), "the parent's value");
        assert_eq!(global.get(&heap, "x"), Some(n(3)), "into the parent's cell");
        assert_eq!(
            hosted.get(&heap.borrow(), 1),
            None,
            "the host's own cell still holds `UNBOUND`"
        );
        assert_eq!(hosted.read_cold(&heap, 1), Some(n(4)));
        assert!(hosted.assignee(&heap.borrow(), 2).is_none(), "a weak child");
    }

    /// A table is linked in the namespace it was compiled in (#836): a debug
    /// build refuses another before anything links, and a table compiled
    /// with no namespace, `compiled_in` 0, links in any.
    #[test]
    fn a_table_is_linked_in_the_namespace_it_was_compiled_in() {
        let heap = new_shared_heap();
        let compiled = Rc::new(Environment::with_heap(&heap));
        let other = Rc::new(Environment::with_heap(&heap));
        other.define(&heap, "x", n(1));
        let linked = table(&["x"]);
        linked.set_compiled_in(compiled.env_id());
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            linked.link_in(&heap, &other);
        }));
        assert_eq!(refused.is_err(), cfg!(debug_assertions));
        match refused {
            Err(panic) => {
                assert_eq!(
                    panic_message(&*panic),
                    Some("a unit is linked in the namespace it was compiled in (#836)")
                );
                assert!(linked.namespace().is_none(), "refused before it links");
                assert_eq!(linked.entry(0), TaggedValue::UNBOUND);
            }
            Ok(()) => assert_eq!(linked.get(&heap.borrow(), 0), Some(n(1))),
        }

        let at_home = table(&["x"]);
        at_home.set_compiled_in(other.env_id());
        at_home.link_in(&heap, &other);
        assert_eq!(at_home.get(&heap.borrow(), 0), Some(n(1)));
        let anywhere = table(&["x"]);
        anywhere.link_in(&heap, &other);
        assert!(Rc::ptr_eq(anywhere.namespace().unwrap(), &other));
        assert_eq!(anywhere.get(&heap.borrow(), 0), Some(n(1)));
    }

    /// The cold read's check (#836): a placeholder a table links is its
    /// namespace's store's entry, which the pass at the sweep's start keeps
    /// while the table is traced. One taken out of the store by hand, as a
    /// pass that dropped it while a traced table linked it would leave it,
    /// is refused at the next cold read, before anything reads its cell.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "is no longer its namespace's store's entry")]
    fn a_check_build_refuses_a_linked_placeholder_out_of_its_store() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let linked = table(&["later"]);
        linked.link_in(&heap, &ns);
        let store = ns.weak_entries().expect("its store");
        store.take("later").expect("the placeholder");
        linked.read_cold(&heap, 0);
    }

    /// The pass at the sweep's start (#836) keeps a placeholder a traced
    /// link table marks, in its store, with its pairs, and drops the ones
    /// nothing marks: out of the store, their counts and charges given back,
    /// and freed by the sweep, their cells with them. The namespace is rooted too, so a
    /// store or list traced as a root would keep the unmarked ones and fail
    /// this; two are unmarked, so a pass that skipped one leaves it, which a
    /// check build's `check_swept` refuses.
    #[test]
    fn the_pass_keeps_a_marked_placeholder_and_drops_the_unmarked() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let linked = table(&["kept"]);
        linked.link_in(&heap, &ns);
        let kept = linked.entry(0);
        let dropped = ["dropped-1", "dropped-2"]
            .map(|name| ns.link_record(&heap, name).expect("a placeholder").word());
        let cell = |record: TaggedValue| heap.borrow().record_cell(record);
        let kept_cell = cell(kept);
        let dropped_cells = dropped.map(cell);
        let store = ns.weak_entries().expect("the store");
        let counts = |heap: &crate::Heap| (heap.binding_records(), heap.cells());
        let (records, cells) = counts(&heap.borrow());
        let (charged, external) = (store.charged(), heap.borrow().external_bytes());
        assert_eq!(store.counted(), (3, 3));

        collect_only(&mut heap.borrow_mut(), |visitor| {
            crate::heap::walks::env(visitor, &ns);
            linked.trace(visitor);
        });
        {
            let h = heap.borrow();
            assert!(!h.was_swept(kept), "the linked placeholder");
            assert!(!h.was_swept(kept_cell), "and its cell");
            for &word in dropped.iter().chain(&dropped_cells) {
                assert!(h.was_swept(word), "an unlinked one's pair");
            }
        }
        assert_eq!(
            store.get("kept").map(Record::word),
            Some(kept),
            "the marked one stays in its store"
        );
        assert_eq!(store.get("dropped-1"), None, "the unmarked ones leave it");
        assert_eq!(store.get("dropped-2"), None);
        assert_eq!(store.counted(), (1, 1));
        assert_eq!(store.recount(&heap.borrow()), (1, 1));
        assert_eq!(
            counts(&heap.borrow()),
            (records - 2, cells - 2),
            "their counts given back"
        );
        assert_eq!(
            charged - store.charged(),
            2 * (RC_COUNTS + "dropped-1".len()),
            "and exactly both names' bytes, as the table keeps its capacity"
        );
        assert_eq!(
            heap.borrow().external_bytes(),
            external - (charged - store.charged())
        );
        assert_eq!(
            ns.link_record(&heap, "kept").map(Record::word),
            Some(kept),
            "a link answers the same word"
        );
        linked.link_in(&heap, &ns);
        assert_eq!(linked.entry(0), kept);
    }

    /// The table's sentinel test (#623): built by a struct literal, so a
    /// field added to the table stops this compiling until its tracing is
    /// decided (`docs/GC_DESIGN.md` §5.4, rule 2). Its traced fields each
    /// hold what only they reach: `entries` a record whose namespace was
    /// dropped, which keeps the record, its cell and the value; `namespace`
    /// another namespace, held by nothing else, whose binding of `y` it
    /// keeps (#836). Two namespaces, so that neither field's sentinel is
    /// reached through the other.
    #[test]
    fn link_table_fields() {
        let heap = new_shared_heap();
        let mut s = Sentinels::new(&heap.borrow_mut());
        let value = s.pair(
            &heap.borrow_mut(),
            "LinkTable.entries[0]: through x's record and its cell",
        );
        let bound = s.vector(
            &heap.borrow_mut(),
            "LinkTable.namespace: y, bound only there",
        );
        let record = {
            let ns = Rc::new(Environment::with_heap(&heap));
            ns.define(&heap, "x", value);
            ns.local_record("x").expect("x's record").word()
        };
        let namespace = Rc::new(Environment::with_heap(&heap));
        namespace.define(&heap, "y", bound);
        let linked = LinkTable {
            entries: Box::new([ValueSlot::new(record)]),
            names: Box::new([Rc::from("x")]),
            // Indices, untraced: a pinned entry is an entry, which
            // `a_pinned_entry_keeps_its_record_before_the_table_is_linked`
            // checks.
            pinned: Box::default(),
            namespace: OnceCell::from(namespace),
            compiled_in: Cell::new(0),
            charge: OnceCell::new(),
        };
        collect_only(&mut heap.borrow_mut(), |visitor| linked.trace(visitor));
        s.assert_survived(&heap.borrow());
    }

    /// A table made with a link (#837), over a record a library's namespace
    /// holds, and a use site that binds the same spelling to something
    /// else: the pinned entry, index 1 beside the unlinked `f` at 0.
    fn pinned_table(
        heap: &crate::heap::SharedHeap,
    ) -> (LinkTable, Rc<Environment>, Rc<Environment>) {
        let library = Rc::new(Environment::with_heap(heap));
        library.define(heap, "f", n(1));
        let site = Rc::new(Environment::with_heap(heap));
        site.define(heap, "f", n(100));
        let record = library.local_record("f").unwrap();
        let linked = LinkTable::with_links(
            Box::new([Rc::from("f"), Rc::from("f")]),
            &[None, Some(BindingLink::new(record))],
        );
        (linked, library, site)
    }

    /// `with_links` presets a linked entry with its record and pins it;
    /// `link_in` leaves it, on the first link and on a second, and links
    /// the rest as before. Two entries share the spelling and read two
    /// bindings: the library's through the pin, the use site's by name.
    #[test]
    fn link_in_skips_a_pinned_entry_and_keeps_its_word() {
        let heap = new_shared_heap();
        let (linked, library, site) = pinned_table(&heap);
        let word = library.local_record("f").unwrap().word();
        assert_eq!(linked.pinned(), &[1]);
        assert!(linked.is_pinned(1) && !linked.is_pinned(0));
        assert_eq!(linked.entry(1), word, "preset before any link");
        assert_eq!(linked.entry(0), TaggedValue::UNBOUND);
        assert_eq!((&**linked.name(0), &**linked.name(1)), ("f", "f"));

        linked.link_in(&heap, &site);
        assert_eq!(linked.entry(1), word, "left alone by the link");
        assert_eq!(linked.entry(0), site.local_record("f").unwrap().word());
        linked.link_in(&heap, &site);
        assert_eq!(linked.entry(1), word, "and by a second");
        let get = |k| linked.get(&heap.borrow(), k);
        assert_eq!((get(0), get(1)), (Some(n(100)), Some(n(1))));
        library.define(&heap, "f", n(2));
        assert_eq!(get(1), Some(n(2)), "the library's binding as it is now");

        // A store through the pin writes the library's cell.
        let (to, old) = linked.assignee(&heap.borrow(), 1).expect("its cell");
        assert_eq!(old, n(2));
        LinkTable::assign(&heap.borrow_mut(), to, n(3));
        assert_eq!(library.get(&heap, "f"), Some(n(3)));
        assert_eq!(site.get(&heap, "f"), Some(n(100)), "not the use site's");
    }

    /// A link in another namespace (a release build's path; a debug build
    /// refuses it after the relink) relinks against the first, so the
    /// unpinned `f` stays the use site's record, never `other`'s, and the
    /// pinned entry is left as it was.
    #[test]
    fn a_relink_leaves_a_pinned_entry() {
        let heap = new_shared_heap();
        let (linked, library, site) = pinned_table(&heap);
        let word = library.local_record("f").unwrap().word();
        linked.link_in(&heap, &site);
        let other = Rc::new(Environment::with_heap(&heap));
        other.define(&heap, "f", n(7));
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            linked.link_in(&heap, &other);
        }));
        assert_eq!(linked.entry(1), word, "the pin, left");
        assert_eq!(
            linked.entry(0),
            site.local_record("f").unwrap().word(),
            "relinked against the first namespace"
        );
        assert_ne!(linked.entry(0), other.local_record("f").unwrap().word());
    }

    /// `read_cold` never goes by name for a pinned entry (C2): it answers
    /// `None`, though the use site binds the spelling, where an unpinned
    /// entry over the same kind of record is read by name. Here the pinned
    /// record's cell holds `UNBOUND`, as that of a name its library does not
    /// bind does (#1598), to reach the cold path at all. (`assignee` resolves no cell for this record
    /// pinned or not, since `assignee_cold` follows only a read-through
    /// record: its refusal is
    /// `assignee_never_resolves_a_pinned_read_through_record`'s.)
    #[test]
    fn the_cold_paths_never_read_or_write_a_pinned_entry_by_name() {
        let heap = new_shared_heap();
        let site = Rc::new(Environment::with_heap(&heap));
        site.define(&heap, "f", n(100));
        let record = {
            let h = heap.borrow_mut();
            let cell = BindingCell::free(&h, TaggedValue::UNBOUND);
            Record::new(&h, cell)
        };
        let linked =
            LinkTable::with_links(Box::new([Rc::from("f")]), &[Some(BindingLink::new(record))]);
        linked.link_in(&heap, &site);
        assert_eq!(linked.get(&heap.borrow(), 0), None);
        assert_eq!(linked.read_cold(&heap, 0), None, "never the use site's `f`");
        assert_eq!(site.get(&heap, "f"), Some(n(100)));

        // Read before it is linked, too.
        let unlinked =
            LinkTable::with_links(Box::new([Rc::from("f")]), &[Some(BindingLink::new(record))]);
        assert_eq!(unlinked.read_cold(&heap, 0), None);
    }

    /// `assignee_cold`'s refusal of a pinned entry (C2): a pinned host
    /// namespace's read-through record over a bound parent, which a check
    /// build's `link_in` refuses and so only a release build could link,
    /// resolves no cell, where unpinned it resolves the parent's, as a
    /// store by name would; and `read_cold` reads no parent through it.
    /// The table is made by hand, linked, around the kind check.
    #[test]
    fn assignee_never_resolves_a_pinned_read_through_record() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        global.define(&heap, "x", n(1));
        let host = Rc::new(Environment::host_namespace(Rc::clone(&global)));
        let read_through = host.link_record(&heap, "x").unwrap();
        let made = |pinned: &[super::LinkIdx]| LinkTable {
            entries: Box::new([ValueSlot::new(read_through.word())]),
            names: Box::new([Rc::from("x")]),
            pinned: pinned.into(),
            namespace: OnceCell::from(Rc::clone(&host)),
            compiled_in: Cell::new(0),
            charge: OnceCell::new(),
        };
        let unpinned = made(&[]);
        let (_, old) = unpinned
            .assignee(&heap.borrow(), 0)
            .expect("the parent's cell, unpinned");
        assert_eq!(old, n(1));
        assert_eq!(unpinned.read_cold(&heap, 0), Some(n(1)));

        let pinned = made(&[0]);
        assert!(
            pinned.assignee(&heap.borrow(), 0).is_none(),
            "no cell resolved through a pinned entry"
        );
        assert_eq!(pinned.read_cold(&heap, 0), None);
        assert_eq!(global.get(&heap, "x"), Some(n(1)));
    }

    /// A pinned entry is an entry: a collection that traces only the table,
    /// before it is linked, keeps the record, its cell and the value, with
    /// the namespace that held the record dropped.
    #[test]
    fn a_pinned_entry_keeps_its_record_before_the_table_is_linked() {
        let heap = new_shared_heap();
        let mut s = Sentinels::new(&heap.borrow_mut());
        let value = s.pair(
            &heap.borrow_mut(),
            "LinkTable.entries[0], pinned: through f's record and its cell",
        );
        let record = {
            let ns = Rc::new(Environment::with_heap(&heap));
            ns.define(&heap, "f", value);
            ns.local_record("f").unwrap()
        };
        let linked =
            LinkTable::with_links(Box::new([Rc::from("f")]), &[Some(BindingLink::new(record))]);
        collect_only(&mut heap.borrow_mut(), |visitor| linked.trace(visitor));
        s.assert_survived(&heap.borrow());
        assert_eq!(linked.entry(0), record.word());
    }

    /// The kind check (C13): a pinned placeholder, read-through record or
    /// by-name record is refused by a check build's `link_in`, before
    /// anything links.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    fn a_check_build_refuses_a_pinned_record_of_the_wrong_kind() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let global = Rc::new(Environment::with_heap(&heap));
        global.define(&heap, "x", n(1));
        let host = Rc::new(Environment::host_namespace(Rc::clone(&global)));
        let placeholder = ns.link_record(&heap, "later").unwrap();
        let read_through = host.link_record(&heap, "x").unwrap();
        let by_name = Record::from_word(heap.borrow().by_name_record());
        for (kind, record) in [
            ("a placeholder", placeholder),
            ("a read-through record", read_through),
            ("the by-name record", by_name),
        ] {
            let linked =
                LinkTable::with_links(Box::new([Rc::from("y")]), &[Some(BindingLink::new(record))]);
            let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                linked.link_in(&heap, &ns);
            }))
            .expect_err(kind);
            let message = panic_message(&*refused).unwrap_or_default();
            assert!(
                message
                    .contains("holds a placeholder, a read-through record or the by-name record"),
                "{kind}: {message}"
            );
            assert!(
                linked.namespace().is_none(),
                "{kind}: refused before it links"
            );
        }
    }

    /// A macro object's carried relink (#837) is held to the same kinds,
    /// where the object is allocated: a check build refuses one over a
    /// record of `kind`, wherever it stands among the object's relinks,
    /// naming the kind and the spelling, before it makes
    /// the object: the heap has allocated nothing more when the refusal
    /// unwinds (`bytes_allocated`, which every allocation moves; the live
    /// bytes are the last collection's and would read 0 either way). Here,
    /// beside the pinned entry's refusal, since a carried record is pinned
    /// in some later unit's table, and both ask
    /// `Record::refused_as_a_link`. A record of the plain kind is taken,
    /// and charged.
    fn assert_a_carried_relink_is_refused(
        heap: &crate::heap::SharedHeap,
        record: Record,
        kind: &str,
    ) {
        use crate::binding_record::CarriedRelink;
        use crate::compiled_macro::CompiledMacro;
        use std::collections::{HashMap, HashSet};

        let compiled = || {
            Rc::new(CompiledMacro {
                written_by: None,
                name: Rc::from("m"),
                rules: vec![],
                max_pvars: 0,
                definition_scopes: crate::ScopeSet::new(),
                template_symbols: HashSet::new(),
                inherited_identifiers: HashMap::new(),
                definition_env: None,
                foreign_expansions: vec![],
            })
        };
        let relink = |record| {
            CarriedRelink::new(
                Rc::from("secret.1"),
                crate::ScopeId(7),
                Rc::from("secret"),
                BindingLink::new(record),
            )
        };
        let ns = Rc::new(Environment::with_heap(heap));
        ns.define(heap, "x", n(1));
        let plain = ns.local_record("x").unwrap();
        // Alone, and after and before a record that is taken: every relink
        // is asked, wherever it stands among them.
        let bytes = heap.borrow().bytes_allocated();
        for relinks in [
            vec![relink(record)],
            vec![relink(plain), relink(record)],
            vec![relink(record), relink(plain)],
        ] {
            let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                heap.borrow_mut()
                    .alloc_macro_with_relinks(compiled(), vec![], relinks);
            }))
            .expect_err(kind);
            let message = panic_message(&*refused).unwrap_or_default();
            assert!(
                message.contains(&format!(
                    "a macro's carried relink for \"secret.1\" holds {kind}"
                )),
                "{kind}: {message}"
            );
            assert_eq!(
                heap.borrow().bytes_allocated(),
                bytes,
                "{kind}: refused before the object is made"
            );
        }
        let mac =
            heap.borrow_mut()
                .alloc_macro_with_relinks(compiled(), vec![], vec![relink(plain)]);
        assert_eq!(heap.borrow().macro_relinks(mac).len(), 1);
        assert!(
            heap.borrow().bytes_allocated() > bytes,
            "the counter the refusal is held to moves when an object is made"
        );
    }

    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    fn a_check_build_refuses_a_carried_placeholder() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let placeholder = ns.link_record(&heap, "later").unwrap();
        assert_a_carried_relink_is_refused(&heap, placeholder, "a placeholder");
    }

    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    fn a_check_build_refuses_a_carried_read_through_record() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        global.define(&heap, "x", n(1));
        let host = Rc::new(Environment::host_namespace(Rc::clone(&global)));
        let read_through = host.link_record(&heap, "x").unwrap();
        assert_a_carried_relink_is_refused(&heap, read_through, "a read-through record");
    }

    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    fn a_check_build_refuses_the_carried_by_name_record() {
        let heap = new_shared_heap();
        let by_name = Record::from_word(heap.borrow().by_name_record());
        assert_a_carried_relink_is_refused(&heap, by_name, "the by-name record");
    }

    /// A macro carries relinked identifiers only (#837): a check build
    /// refuses a `Carried` whose handle early binding branded, naming the
    /// spelling, where a context stores it (`Carried::into_stored`), and
    /// makes no object. `Carried`'s fields are public, so the handle may
    /// be any a context answered; stored, `Cx::macro_relinks` would read it
    /// back as relinked. The same record relinked is taken.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    fn a_check_build_refuses_a_carried_early_link() {
        use crate::binding_record::Carried;
        use crate::compiled_macro::CompiledMacro;
        use crate::environment::RelinkTarget;
        use crate::literal_pool::LinkKind;
        use crate::namespace_view::NamespaceView;
        use std::collections::{HashMap, HashSet};

        let compiled = || {
            Rc::new(CompiledMacro {
                written_by: None,
                name: Rc::from("m"),
                rules: vec![],
                max_pvars: 0,
                definition_scopes: crate::ScopeSet::new(),
                template_symbols: HashSet::new(),
                inherited_identifiers: HashMap::new(),
                definition_env: None,
                foreign_expansions: vec![],
            })
        };
        fn carried(link: crate::Linkable<'_>) -> Carried<'_> {
            Carried {
                spelling: Rc::from("secret.1"),
                guard: crate::ScopeId(7),
                written: Rc::from("secret"),
                link,
            }
        }
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        ns.define(&heap, "secret", n(1));
        let bytes = heap.borrow().bytes_allocated();
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::NoGcScope::with_cx(&heap, |cx| {
                let (_, early) = cx.early_link(NamespaceView::of(&ns), "secret").unwrap();
                assert_eq!(early.kind(), LinkKind::Early);
                cx.alloc_macro_with_relinks(compiled(), vec![], vec![carried(early)]);
            })
        }))
        .expect_err("an early-bound handle");
        let message = panic_message(&*refused).unwrap_or_default();
        assert!(
            message.contains("a macro's carried relink for \"secret.1\" holds an early-bound link"),
            "{message}"
        );
        assert_eq!(
            heap.borrow().bytes_allocated(),
            bytes,
            "refused before the object is made"
        );
        crate::NoGcScope::with_cx(&heap, |cx| {
            let relinked = cx
                .relink_link(NamespaceView::of(&ns), "secret", RelinkTarget::ByName)
                .unwrap();
            let mac = cx.alloc_macro_with_relinks(compiled(), vec![], vec![carried(relinked)]);
            assert_eq!(cx.macro_relinks(mac).len(), 1);
        });
    }

    /// Linking sets the namespace the table holds (#836): once the
    /// namespace is dropped, a collection with only the table as a root
    /// keeps `x`, which the table links, and `y`, which it does not and
    /// which only the namespace binds.
    #[test]
    fn a_linked_table_holds_its_namespace() {
        let heap = new_shared_heap();
        let mut s = Sentinels::new(&heap.borrow_mut());
        let x = s.pair(&heap.borrow_mut(), "x: linked by the table");
        let y = s.vector(
            &heap.borrow_mut(),
            "y: bound in the namespace the table was linked in, and not linked",
        );
        let linked = table(&["x"]);
        {
            let ns = Rc::new(Environment::with_heap(&heap));
            ns.define(&heap, "x", x);
            ns.define(&heap, "y", y);
            linked.link_in(&heap, &ns);
        }
        collect_only(&mut heap.borrow_mut(), |visitor| linked.trace(visitor));
        s.assert_survived(&heap.borrow());
    }

    /// A table is linked in one namespace (#836): a second link, in another,
    /// relinks against the first, so that the table never names one
    /// namespace's records while it holds another, and a debug build then
    /// refuses it. One test for every build, so that the debug lane tests the
    /// relink a release build relies on.
    #[test]
    fn a_second_namespace_relinks_in_the_first() {
        let heap = new_shared_heap();
        let linked = table(&["x"]);
        let first = Rc::new(Environment::with_heap(&heap));
        let second = Rc::new(Environment::with_heap(&heap));
        first.define(&heap, "x", TaggedValue::fixnum(1));
        second.define(&heap, "x", TaggedValue::fixnum(2));
        linked.link_in(&heap, &first);
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            linked.link_in(&heap, &second);
        }));
        assert_eq!(
            refused.is_err(),
            cfg!(debug_assertions),
            "a debug build refuses it; a release build relinks silently"
        );
        if let Err(panic) = refused {
            assert_eq!(
                panic_message(&*panic),
                Some("a unit's table is linked in one namespace (#836)")
            );
        }
        assert_eq!(
            linked.entry(0),
            first.local_record("x").unwrap().word(),
            "linked against the first namespace"
        );
    }
}
