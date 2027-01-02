//! A namespace's macro-introduced top-level definitions as the VM holds
//! them, and what a collection drops of them (GC stage 5c.9, #1055;
//! `docs/GC_DESIGN.md` §9.10).
//!
//! The VM renames each such definition to a global of its own (`state #12`)
//! and records its identity here: the spelling, the scope set it was
//! introduced at, and the renamed global. The global's binding record is
//! here too, and in no slot: a slot is a namespace's for good (D1), and a
//! program that expands such a macro `n` times makes `n` of these, all but
//! the last few of them out of its reach. The tree-walker files the same
//! definitions as scoped entries (`ScopedBinding` in `environment.rs`),
//! which are held and dropped by the same rule. So are, on both backends,
//! the keywords that a macro introduces (#1448).
//!
//! **Weak** (`PRD/GC_PRD.md` §11.6). A definition is reachable in two ways:
//! - by its **record**, from the code that links it: a unit's link table, a
//!   carried relink, a linked node of the tree-walker's;
//! - by its **scopes**, from a reference not compiled yet. Such a reference
//!   reaches a binder only if it carries the binder's newest scope
//!   ([`ScopeSet::binds`]), which is the introducing expansion's
//!   ([`ScopeSet::introducing_scope`]), so a definition whose introducing
//!   scope nothing live carries is one no later form can name.
//!
//! So the namespace's trace does not mark a record it holds here. It shows
//! it to the marking with its introducing scope (`walks::introduced`), which
//! marks it once a live holder of that scope is found, whenever in the
//! marking that is, and never otherwise; a link marks it as it marks any
//! record. What is left unmarked neither reaches, and the pass after the
//! major ([`Environment::release_introduced`]) drops it. The shape is an
//! ephemeron's, the scope the key: a definition whose own value alone
//! carries its scope, a macro that names itself, is garbage, where a trace
//! that marked it and asked afterwards would keep it for good.
//!
//! **Before its `Define` runs** a definition's record is a placeholder
//! (#836), made here when the code that defines it links it
//! ([`IntroducedGlobals::link`]), and not in the namespace's
//! `PlaceholderStore`, so that the identity and the record live and die
//! together: a collection between the two would otherwise drop the identity
//! and leave the definition a slot's, for good.
//!
//! [`Environment::release_introduced`]: crate::environment::Environment::release_introduced

use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::Trace;
use crate::binding_record::{BindingCell, Record};
use crate::environment::{RC_COUNTS, hash_table_bytes, visit_candidates};
use crate::heap::{Heap, walks};
use crate::scope::{ScopeId, ScopeSet};
use crate::scope_index::{INDEX_ABOVE, ScopeIndex};
use crate::tagged_value::TaggedValue;

/// One namespace's renamed globals: see the [module](self).
///
/// Written in a namespace of either kind, never in a frame (#835).
#[derive(Debug, Default)]
pub(crate) struct IntroducedGlobals {
    /// Per spelling, the definitions of it: what a reference is resolved
    /// against.
    spellings: FxHashMap<Rc<str>, Introduced>,
    /// Per renamed global, its record: what a link, a definition and a
    /// resolved reference find it by.
    globals: FxHashMap<Rc<str>, Renamed>,
    /// The bytes of the renamed globals' names, `globals`' keys, which the
    /// namespace charges as it does a slot's.
    names: usize,
}

/// One spelling's macro-introduced top-level definitions the VM renamed, in
/// the order they were recorded: the scope set each was introduced at, which
/// is its identity, and the global it was renamed to.
///
/// Indexed by scope once there are more than a scan should visit
/// ([`ScopeIndex`]), so that neither recording one nor resolving a reference
/// visits every definition of the spelling. Each was a scan once, and each
/// made `n` expansions of one spelling quadratic: recording, until the
/// identities were keyed by their scope set, and resolving, until the index
/// (#613).
#[derive(Debug, Default)]
struct Introduced {
    identities: Vec<(ScopeSet, Rc<str>)>,
    index: Option<Box<ScopeIndex>>,
}

/// One renamed global.
#[derive(Debug)]
struct Renamed {
    /// The spelling its definition was written with, whose identities hold
    /// it.
    spelling: Rc<str>,
    /// The scope of the expansion that introduced it. `None` for an identity
    /// at the empty set, which every reference reaches: never dropped. The
    /// VM renames no such definition.
    scope: Option<ScopeId>,
    /// Its binding record: a placeholder from the first link of the global
    /// until its `Define` runs, and `None` until that link. An identity
    /// recorded for code that is never loaded has none.
    record: Option<Record>,
}

/// What an identity's recording did to the tables, for its namespace to
/// charge.
pub(crate) struct Recorded {
    /// The spelling's buffers before and after, in bytes.
    pub(crate) buffers: (usize, usize),
    /// Whether one of the tables reallocated.
    pub(crate) grew: bool,
}

/// What a definition of a renamed global did ([`IntroducedGlobals::define`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Defined {
    /// Bound the record a link had made, or stored into the binding: counted
    /// already.
    Counted,
    /// Made the record and its cell, which no link had.
    Made,
}

impl Introduced {
    /// Where the identity at exactly `scopes` is.
    fn position(&self, scopes: &ScopeSet) -> Option<usize> {
        match &self.index {
            Some(index) => index
                .exact(scopes)
                .find(|&i| self.identities[i].0 == *scopes),
            None => self.identities.iter().position(|(s, _)| s == scopes),
        }
    }

    /// The bytes of this spelling's buffers at their capacities, as a
    /// namespace charges them (`NamespaceCharge`): the identities, and the
    /// boxed index once there is one. Not the names the identities hold,
    /// each the key of the global's entry, which counts it.
    fn buffer_bytes(&self) -> usize {
        self.identities.capacity() * size_of::<(ScopeSet, Rc<str>)>()
            + self
                .index
                .as_ref()
                .map_or(0, |index| size_of::<ScopeIndex>() + index.buffer_bytes())
    }

    /// Record a definition. One already recorded at the same scopes is
    /// overwritten, which happens when one expansion is compiled twice.
    fn record(&mut self, scopes: ScopeSet, renamed_to: Rc<str>) {
        if let Some(i) = self.position(&scopes) {
            self.identities[i].1 = renamed_to;
            return;
        }
        if let Some(index) = &mut self.index {
            index.push(&scopes);
        }
        self.identities.push((scopes, renamed_to));
        if self.index.is_none() {
            self.index_if_long();
        }
    }

    /// Build the index of a list longer than a scan should visit.
    fn index_if_long(&mut self) {
        if self.identities.len() > INDEX_ABOVE {
            let sets = self.identities.iter().map(|(scopes, _)| scopes);
            self.index = Some(Box::new(ScopeIndex::of(sets)));
        }
    }

    /// Drop each identity whose global is in `dead`, and index what is left
    /// again: a position is an index's one word for a binding, and every
    /// later one's has moved.
    fn release(&mut self, dead: &FxHashSet<Rc<str>>) {
        self.identities
            .retain(|(_, renamed)| !dead.contains(renamed));
        self.identities.shrink_to(self.identities.len() * 2);
        self.index = None;
        self.index_if_long();
    }
}

impl IntroducedGlobals {
    /// Whether nothing is recorded.
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.spellings.is_empty()
    }

    /// Whether the marking has anything to ask of these.
    #[inline]
    pub(crate) fn holds_records(&self) -> bool {
        !self.globals.is_empty()
    }

    /// Whether any definition of `name` is recorded.
    pub(crate) fn names(&self, name: &str) -> bool {
        self.spellings
            .get(name)
            .is_some_and(|introduced| !introduced.identities.is_empty())
    }

    /// The global the definition of `name` at exactly `scopes` was renamed
    /// to.
    pub(crate) fn renamed_to(&self, name: &str, scopes: &ScopeSet) -> Option<&Rc<str>> {
        let introduced = self.spellings.get(name)?;
        introduced
            .position(scopes)
            .map(|i| &introduced.identities[i].1)
    }

    /// Each definition of `name`, in the order they were recorded: its
    /// identity and the global it was renamed to.
    pub(crate) fn identities(&self, name: &str) -> &[(ScopeSet, Rc<str>)] {
        self.spellings
            .get(name)
            .map_or(&[], |introduced| &introduced.identities)
    }

    /// Call `f` with each definition of `name` that captures `reference`,
    /// newest first.
    pub(crate) fn for_each_candidate(
        &self,
        name: &str,
        reference: &ScopeSet,
        mut f: impl FnMut(&ScopeSet, &Rc<str>),
    ) {
        let Some(introduced) = self.spellings.get(name) else {
            return;
        };
        visit_candidates(
            &introduced.identities,
            introduced.index.as_deref(),
            reference,
            |_, (scopes, renamed_to)| {
                if scopes.binds(reference) {
                    f(scopes, renamed_to);
                }
            },
        );
    }

    /// Record that the definition of `name` at `scopes` was renamed to the
    /// global `renamed_to`.
    pub(crate) fn record(
        &mut self,
        name: Rc<str>,
        scopes: ScopeSet,
        renamed_to: Rc<str>,
    ) -> Recorded {
        let capacity = (self.spellings.capacity(), self.globals.capacity());
        let scope = scopes.introducing_scope();
        debug_assert!(scope.is_some(), "an introduced definition carries a scope");
        if !self.globals.contains_key(&*renamed_to) {
            self.names += RC_COUNTS + renamed_to.len();
            self.globals.insert(
                Rc::clone(&renamed_to),
                Renamed {
                    spelling: Rc::clone(&name),
                    scope,
                    record: None,
                },
            );
        }
        let introduced = self.spellings.entry(name).or_default();
        let before = introduced.buffer_bytes();
        introduced.record(scopes, renamed_to);
        let after = introduced.buffer_bytes();
        Recorded {
            buffers: (before, after),
            grew: capacity != (self.spellings.capacity(), self.globals.capacity()),
        }
    }

    /// The record of the renamed global `renamed`, a placeholder until its
    /// `Define` runs; `None` for any other name, and before anything links
    /// it.
    #[inline]
    pub(crate) fn record_of(&self, renamed: &str) -> Option<Record> {
        self.globals.get(renamed)?.record
    }

    /// The record code links for `renamed`, and whether this made it: the
    /// global's, or a placeholder over a cell of the namespace numbered
    /// `env_id` that holds `UNBOUND`, which its `Define` binds. `None` for a
    /// name that is no renamed global.
    pub(crate) fn link(
        &mut self,
        heap: &Heap,
        renamed: &str,
        env_id: u64,
    ) -> Option<(Record, bool)> {
        let global = self.globals.get_mut(renamed)?;
        if let Some(record) = global.record {
            return Some((record, false));
        }
        heap.note_introduced();
        // Allocation never collects (`docs/GC_DESIGN.md` §6): the cell is
        // held in a local until the record holds it.
        let cell = BindingCell::new_own(heap, TaggedValue::UNBOUND, env_id);
        let record = Record::placeholder(heap, cell);
        global.record = Some(record);
        Some((record, true))
    }

    /// Bind the renamed global `renamed` to `value`: its placeholder adopted,
    /// keeping its word, or, defined before, a store into its cell, which is
    /// always the namespace's own. `None`, and nothing done, for a name that
    /// is no renamed global.
    pub(crate) fn define(
        &mut self,
        heap: &Heap,
        renamed: &str,
        value: TaggedValue,
        env_id: u64,
    ) -> Option<Defined> {
        use crate::census::{Site, store};
        let global = self.globals.get_mut(renamed)?;
        if let Some(record) = global.record
            && !record.is_placeholder(heap)
        {
            record.tell_of_rebinding(heap, env_id, value);
            record.cell(heap).bind(heap, value, Site::EnvDefine);
            return Some(Defined::Counted);
        }
        store(Site::EnvDefine, None, value);
        let cell = BindingCell::new_own(heap, value, env_id);
        Some(match global.record {
            // The placeholder's own `UNBOUND` cell is garbage, and the fresh
            // one is counted in its place.
            Some(placeholder) => {
                placeholder.adopt(heap, cell);
                Defined::Counted
            }
            None => {
                heap.note_introduced();
                global.record = Some(Record::new(heap, cell));
                Defined::Made
            }
        })
    }

    /// The record of the renamed global `renamed`, taken out, for an import
    /// of that name to put in a slot. A program can write the name only
    /// between bars, and only by guessing a scope's number.
    pub(crate) fn take(&mut self, renamed: &str) -> Option<Record> {
        self.globals.get(renamed)?.record?;
        let (name, global) = self.globals.remove_entry(renamed)?;
        self.names -= RC_COUNTS + name.len();
        global.record
    }

    /// Drop each definition that `live` says no marking reached: a record
    /// not marked, or, where nothing linked one, an identity whose scope is
    /// not `carried`. The introducing scopes of what went are pushed onto
    /// `gone`. Answers how many records went, and the bytes the spellings'
    /// buffers held before and after.
    pub(crate) fn release(
        &mut self,
        live: &mut dyn FnMut(TaggedValue) -> bool,
        carried: &dyn Fn(ScopeId) -> bool,
        gone: &mut Vec<ScopeId>,
    ) -> (usize, (usize, usize)) {
        let mut dead = FxHashSet::default();
        let mut spellings = FxHashSet::default();
        let mut records = 0;
        for (renamed, global) in self.globals.extract_if(|_, global| {
            let Some(scope) = global.scope else {
                return false;
            };
            !match global.record {
                Some(record) => live(record.word()),
                None => carried(scope),
            }
        }) {
            self.names -= RC_COUNTS + renamed.len();
            records += usize::from(global.record.is_some());
            gone.extend(global.scope);
            dead.insert(renamed);
            spellings.insert(global.spelling);
        }
        if dead.is_empty() {
            return (0, (0, 0));
        }
        let (mut before, mut after) = (0, 0);
        for spelling in &spellings {
            let introduced = self
                .spellings
                .get_mut(spelling)
                .expect("a renamed global's spelling holds its identity");
            before += introduced.buffer_bytes();
            introduced.release(&dead);
            if introduced.identities.is_empty() {
                self.spellings.remove(spelling);
            } else {
                after += introduced.buffer_bytes();
            }
        }
        // Each table to twice what is left, where it has a larger one, by
        // `PlaceholderStore`'s rule: a function of what lives, so that a
        // stream of expansions leaves the same charge after each collection.
        self.spellings.shrink_to(self.spellings.len() * 2);
        self.globals.shrink_to(self.globals.len() * 2);
        (records, (before, after))
    }

    /// What the two tables hold, at their capacities, with the renamed
    /// globals' names: a namespace's charge for them, beside the spellings'
    /// buffers, which it sums as they change.
    pub(crate) fn table_bytes(&self) -> usize {
        hash_table_bytes::<Rc<str>, Introduced>(self.spellings.capacity())
            + hash_table_bytes::<Rc<str>, Renamed>(self.globals.capacity())
            + self.names
    }

    /// Each record held, for the tests' recount.
    #[cfg(test)]
    pub(crate) fn records(&self) -> impl Iterator<Item = Record> + '_ {
        self.globals.values().filter_map(|global| global.record)
    }

    /// The spellings' buffers, summed by a walk, which the running sum
    /// spares the recharges.
    #[cfg(test)]
    pub(crate) fn buffer_bytes(&self) -> usize {
        self.spellings.values().map(Introduced::buffer_bytes).sum()
    }
}

impl Trace for IntroducedGlobals {
    /// Each record, weakly: shown with its introducing scope, and marked if
    /// that is carried (the [module](self)).
    fn trace<V: crate::heap::gc::SlotVisitor + ?Sized>(&self, visitor: &mut V) {
        let IntroducedGlobals {
            // Spellings, scope sets and the names of the globals below.
            spellings: _,
            globals,
            // A count of bytes.
            names: _,
        } = self;
        for global in globals.values() {
            let Renamed {
                // A name.
                spelling: _,
                scope,
                record,
            } = global;
            if let Some(record) = record {
                walks::introduced(visitor, *scope, record.word());
            }
        }
    }
}

/// The rule on both kinds of definition a namespace holds weakly: the VM's
/// renamed globals, here, and the tree-walker's scoped entries
/// (`ScopedBinding::weak`). On whole programs, in each backend:
/// `crates/patina-tests/tests/hygiene_matrix.rs`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiled_macro::CompiledMacro;
    use crate::environment::{Environment, RelinkTarget};
    use crate::heap::trace_sentinels::collect_only;
    use crate::heap::{SharedHeap, new_shared_heap};
    use crate::link_table::LinkTable;
    use std::collections::{HashMap, HashSet};

    /// How a definition is held: a VM's renamed global, or a scoped entry.
    #[derive(Clone, Copy, Debug)]
    enum Held {
        Renamed,
        Scoped,
    }
    const EACH: [Held; 2] = [Held::Renamed, Held::Scoped];

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    fn at(ids: &[usize]) -> ScopeSet {
        ScopeSet::from_iter(ids.iter().map(|&id| ScopeId(id)))
    }

    fn renamed(name: &str, scopes: &ScopeSet) -> Rc<str> {
        let ids: Vec<String> = scopes.iter().map(|scope| scope.0.to_string()).collect();
        Rc::from(format!("{name} #{}", ids.join(".")))
    }

    /// Define `name` at `scopes`, as a backend that holds it so does.
    fn introduce(
        heap: &SharedHeap,
        ns: &Environment,
        held: Held,
        name: &str,
        scopes: ScopeSet,
        value: TaggedValue,
    ) {
        match held {
            Held::Renamed => {
                let global = renamed(name, &scopes);
                ns.define_introduced_global(name.into(), scopes, Rc::clone(&global));
                ns.link_record(heap, &*global).expect("a renamed global");
                ns.define(heap, global, value);
            }
            Held::Scoped => ns.define_with_scopes(heap, name, scopes, value),
        }
    }

    /// Collect with `env` and `values` for roots, `env` first or last: a
    /// definition met before its scope's carrier waits for it, and one met
    /// after is marked at once.
    fn collect(heap: &SharedHeap, env: &Rc<Environment>, values: &[TaggedValue], first: bool) {
        collect_only(&mut heap.borrow_mut(), |visitor| {
            if first {
                walks::env(visitor, env);
            }
            for &value in values {
                visitor.pinned(value.to_word());
            }
            if !first {
                walks::env(visitor, env);
            }
        });
        assert_eq!(env.counted(), env.recount(&heap.borrow()));
    }

    /// What the definitions of `name` that `ns` still holds hold.
    fn values(heap: &SharedHeap, ns: &Environment, name: &str) -> Vec<TaggedValue> {
        let records = ns.introduced_records(heap, name);
        records.iter().map(|record| record.value).collect()
    }

    fn an_identifier(heap: &SharedHeap, name: &str, scopes: ScopeSet) -> TaggedValue {
        heap.borrow_mut().alloc_identifier(name.into(), scopes)
    }

    /// A macro whose template carries `scopes`.
    fn a_macro_at(heap: &SharedHeap, scopes: ScopeSet) -> TaggedValue {
        let compiled = CompiledMacro {
            written_by: None,
            name: Rc::from("m"),
            rules: vec![],
            max_pvars: 0,
            definition_scopes: scopes,
            template_symbols: HashSet::new(),
            inherited_identifiers: HashMap::new(),
            definition_env: None,
            foreign_expansions: vec![],
        };
        heap.borrow_mut().alloc_macro(Rc::new(compiled), vec![])
    }

    /// A live identifier that carries the introducing scope keeps the
    /// definition and what it holds, whichever the marking meets first; one
    /// that carries another of the binder's scopes does not. Nor does the
    /// definition's own set.
    #[test]
    fn a_definition_lives_while_its_introducing_scope_is_carried() {
        for held in EACH {
            for first in [true, false] {
                let heap = new_shared_heap();
                let ns = Rc::new(Environment::with_heap(&heap));
                let value = heap.borrow_mut().alloc_pair(n(7), TaggedValue::NULL);
                introduce(&heap, &ns, held, "state", at(&[3, 9]), value);

                let carrier = an_identifier(&heap, "elsewhere", at(&[3, 9, 12]));
                collect(&heap, &ns, &[carrier], first);
                assert_eq!(values(&heap, &ns, "state"), [value], "{held:?} {first}");
                assert_eq!(heap.borrow().car(value), n(7));
                assert!(
                    ns.introduced_definition(&heap, "state", &at(&[3, 9, 12]))
                        .is_some()
                );

                let other = an_identifier(&heap, "elsewhere", at(&[3, 12]));
                collect(&heap, &ns, &[other], first);
                assert_eq!(values(&heap, &ns, "state"), [], "{held:?} {first}");
                assert_eq!(ns.counted(), (0, 0));
                assert_eq!(heap.borrow().binding_records(), 0);
                assert_eq!(heap.borrow().cells(), 0);
                assert!(!ns.has_introduced_definition("state"));
            }
        }
    }

    /// Code that links the record keeps the definition with no scope of it
    /// carried, and its identity with it: the link table a unit's `Define`
    /// and references read, a relinked entry pinned.
    #[test]
    fn a_definition_lives_while_code_links_its_record() {
        for held in EACH {
            let heap = new_shared_heap();
            let ns = Rc::new(Environment::with_heap(&heap));
            introduce(&heap, &ns, held, "state", at(&[5]), n(7));
            let found = ns
                .introduced_definition(&heap, "state", &at(&[5]))
                .expect("defined");
            let link = ns
                .relink_record(&heap, "state", RelinkTarget::Introduced(&found))
                .expect("a record");
            let table = Rc::new(LinkTable::with_links(
                Box::new([Rc::from("state")]),
                &[Some(link)],
            ));
            table.link_in(&heap, &ns);
            collect_only(&mut heap.borrow_mut(), |visitor| {
                walks::env(visitor, &ns);
                table.trace(visitor);
            });
            assert_eq!(values(&heap, &ns, "state"), [n(7)], "{held:?}");
            assert_eq!(table.get(&heap.borrow(), 0), Some(n(7)));
            assert_eq!(
                ns.introduced_definition(&heap, "state", &at(&[5])),
                Some(found)
            );
            drop(table);
            collect(&heap, &ns, &[], true);
            assert_eq!(values(&heap, &ns, "state"), [], "{held:?}");
        }
    }

    /// A definition one kept definition's value alone carries the scope of
    /// is kept with it, down a chain; and the chain goes with its first. A
    /// macro that names itself, and two that name each other, carry their
    /// scopes to nobody.
    #[test]
    fn a_definition_is_the_key_of_no_other_but_through_what_it_holds() {
        for held in EACH {
            let heap = new_shared_heap();
            let ns = Rc::new(Environment::with_heap(&heap));
            // Deepest first, so that each waits for the next.
            introduce(&heap, &ns, held, "state", at(&[40]), n(7));
            for scope in (20..40).rev() {
                let next = an_identifier(&heap, "state", at(&[scope + 1]));
                introduce(&heap, &ns, held, "state", at(&[scope]), next);
            }
            for (scope, names) in [(50, 50), (60, 61), (61, 60)] {
                let macro_ = a_macro_at(&heap, at(&[names]));
                introduce(&heap, &ns, held, "keyword", at(&[scope]), macro_);
            }
            let carrier = an_identifier(&heap, "x", at(&[20]));
            for first in [true, false] {
                collect(&heap, &ns, &[carrier], first);
                assert_eq!(values(&heap, &ns, "state").len(), 21, "{held:?} {first}");
                assert_eq!(ns.counted().0, 21, "the keywords went: {held:?} {first}");
            }
            let late = an_identifier(&heap, "x", at(&[31]));
            collect(&heap, &ns, &[late], true);
            assert_eq!(values(&heap, &ns, "state").len(), 10, "{held:?}");
            collect(&heap, &ns, &[], true);
            assert_eq!(ns.counted(), (0, 0));
        }
    }

    /// What is left of a long list is resolved as it was: the index is built
    /// again over the new positions, a definition made next is found beside
    /// them, and the namespace's charge is the one its tables hold.
    #[test]
    fn what_a_collection_leaves_of_a_spelling_resolves_as_before() {
        for held in EACH {
            for kept in [1, 3, INDEX_ABOVE, 3 * INDEX_ABOVE] {
                let heap = new_shared_heap();
                let ns = Rc::new(Environment::with_heap(&heap));
                let empty = ns.charged_bytes().unwrap();
                let total = 20 * INDEX_ABOVE;
                for i in 0..total {
                    introduce(&heap, &ns, held, "state", at(&[100 + i]), n(i as i64));
                }
                let full = ns.charged_bytes().unwrap();
                let step = total / kept;
                let live: Vec<usize> = (0..total).filter(|i| i % step == 0).collect();
                let carriers: Vec<TaggedValue> = live
                    .iter()
                    .map(|i| an_identifier(&heap, "x", at(&[100 + i])))
                    .collect();
                collect(&heap, &ns, &carriers, true);
                introduce(&heap, &ns, held, "state", at(&[99_999]), n(-1));
                for i in 0..total {
                    let found = ns.introduced_definition(&heap, "state", &at(&[8, 100 + i]));
                    assert_eq!(found.is_some(), i % step == 0, "{held:?} {kept} {i}");
                    if let Some(found) = found {
                        let link = ns
                            .relink_record(&heap, "state", RelinkTarget::Introduced(&found))
                            .unwrap();
                        assert_eq!(link.value(&heap.borrow()), Some(n(i as i64)));
                    }
                }
                assert!(
                    ns.introduced_definition(&heap, "state", &at(&[99_999]))
                        .is_some()
                );
                let left = ns.charged_bytes().unwrap();
                assert!(left < full, "{held:?} {kept}: {full} then {left}");
                collect(&heap, &ns, &[], true);
                let tables = ns.charged_bytes().unwrap();
                assert!(tables <= left && tables - empty < 1024, "{held:?} {tables}");
                drop(ns);
                assert_eq!(heap.borrow().external_bytes(), 0);
            }
        }
    }

    /// Until its `Define` runs a renamed global is a placeholder that code
    /// links: kept with that code, adopted by the `Define` in place, and
    /// dropped with its identity where the code goes first.
    #[test]
    fn a_renamed_global_not_defined_yet_lives_with_the_code_that_links_it() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        let global = renamed("state", &at(&[5]));
        let link = |ns: &Rc<Environment>| {
            ns.define_introduced_global("state".into(), at(&[5]), Rc::clone(&global));
            let table = Rc::new(LinkTable::new(Box::new([Rc::clone(&global)])));
            table.link_in(&heap, ns);
            table
        };
        let table = link(&ns);
        let traced = |table: &Rc<LinkTable>| {
            collect_only(&mut heap.borrow_mut(), |visitor| {
                walks::env(visitor, &ns);
                table.trace(visitor);
            });
            assert_eq!(ns.counted(), ns.recount(&heap.borrow()));
        };
        traced(&table);
        assert_eq!(ns.counted(), (1, 1), "the placeholder and its cell");
        assert_eq!(table.get(&heap.borrow(), 0), None);
        assert_eq!(table.read_cold(&heap, 0), None, "unbound");
        assert_eq!(values(&heap, &ns, "state"), []);

        ns.define(&heap, Rc::clone(&global), n(7));
        assert_eq!(table.get(&heap.borrow(), 0), Some(n(7)), "adopted in place");
        assert_eq!(ns.counted(), (1, 1));
        // The unit runs its `Define` again, a continuation re-entered: the
        // binding its other operands link is the one written.
        traced(&table);
        ns.define(&heap, Rc::clone(&global), n(8));
        assert_eq!(table.get(&heap.borrow(), 0), Some(n(8)));
        assert_eq!(values(&heap, &ns, "state"), [n(8)]);

        drop(table);
        collect(&heap, &ns, &[], true);
        assert_eq!(ns.counted(), (0, 0));

        // Never defined, and its code gone.
        drop(link(&ns));
        assert_eq!(ns.counted(), (1, 1));
        collect(&heap, &ns, &[], true);
        assert_eq!(ns.counted(), (0, 0));
        assert!(!ns.has_introduced_definition("state"));
    }

    /// An identity whose code was never loaded has no record, and goes by
    /// its scope alone.
    #[test]
    fn an_identity_with_no_record_goes_by_its_scope() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        introduce(&heap, &ns, Held::Renamed, "other", at(&[4]), n(4));
        ns.define_introduced_global("state".into(), at(&[5]), renamed("state", &at(&[5])));
        let carrier = an_identifier(&heap, "x", at(&[5]));
        collect(&heap, &ns, &[carrier], false);
        assert!(ns.has_introduced_definition("state"));
        assert!(!ns.has_introduced_definition("other"));
        collect(&heap, &ns, &[], false);
        assert!(!ns.has_introduced_definition("state"));
    }

    /// Code in a host namespace links a global's introduced definition by a
    /// read-through record, which keeps it as the global's own code would,
    /// and which the host does not hold: the definition goes with the code.
    #[test]
    fn a_host_namespaces_link_keeps_its_parents_definition() {
        let heap = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&heap));
        let host = Rc::new(Environment::host_namespace(Rc::clone(&global)));
        introduce(&heap, &global, Held::Renamed, "state", at(&[5]), n(7));
        let name = renamed("state", &at(&[5]));
        let table = Rc::new(LinkTable::new(Box::new([name])));
        table.link_in(&heap, &host);
        let read = || {
            let hot = table.get(&heap.borrow(), 0);
            hot.or_else(|| table.read_cold(&heap, 0))
        };
        assert_eq!(read(), Some(n(7)));
        collect_only(&mut heap.borrow_mut(), |visitor| {
            walks::env(visitor, &host);
            table.trace(visitor);
        });
        assert_eq!(values(&heap, &global, "state"), [n(7)]);
        assert_eq!(read(), Some(n(7)));
        drop(table);
        collect(&heap, &host, &[], true);
        assert_eq!(values(&heap, &global, "state"), []);
        assert_eq!(global.counted(), global.recount(&heap.borrow()));
    }

    /// An import under a renamed global's name takes the record to a slot,
    /// held as any import is, and code that linked it reads the import.
    #[test]
    fn an_import_of_a_renamed_globals_name_is_a_slots() {
        let heap = new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        library.define(&heap, "exported", n(9));
        let cell = library.cell_of(&heap, "exported").unwrap();
        let ns = Rc::new(Environment::with_heap(&heap));
        introduce(&heap, &ns, Held::Renamed, "state", at(&[5]), n(7));
        let name = renamed("state", &at(&[5]));
        let record = ns.link_record(&heap, &*name).unwrap();
        ns.import_cell(&heap, Rc::clone(&name), cell);
        assert_eq!(ns.link_record(&heap, &*name), Some(record));
        assert_eq!(record.value(&heap.borrow()), n(9));
        assert_eq!(ns.get(&heap, &name), Some(n(9)));
        collect(&heap, &ns, &[], true);
        assert_eq!(ns.get(&heap, &name), Some(n(9)));
    }

    /// The bindings its trace holds strongly stay: a name-visible scoped
    /// definition, which its bare name reaches, and every binding of a
    /// frame.
    #[test]
    fn a_visible_definition_and_a_frames_stay() {
        let heap = new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&heap));
        ns.define_scoped_definition(&heap, "visible", at(&[3]), n(3));
        // Bound again, a binding is what its last definition made it.
        ns.define_with_scopes(&heap, "both", at(&[4]), n(4));
        ns.define_scoped_definition(&heap, "both", at(&[4]), n(5));
        ns.define_with_scopes(&heap, "gone", at(&[4]), n(6));
        let frame = Rc::new(Environment::child_frame(Rc::clone(&ns)));
        frame.define_with_scopes(&heap, "x", at(&[6]), n(8));
        collect_only(&mut heap.borrow_mut(), |visitor| {
            walks::env(visitor, &frame)
        });
        assert_eq!(ns.get(&heap, "visible"), Some(n(3)));
        assert_eq!(ns.get(&heap, "both"), Some(n(5)));
        assert_eq!(ns.counted(), (2, 2));
        assert_eq!(frame.get_with_scopes(&heap, "x", &at(&[6])), Some(n(8)));
    }
}
