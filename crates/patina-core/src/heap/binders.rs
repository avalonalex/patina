//! The binder table (#1640, stage 1 of syntax-case): what each local name,
//! and each name that a macro introduced at top level, was bound to, and where.
//!
//! The rule is that of `PRD/macro/SYNTAX_CASE_DESIGN.md`, "The rule":
//!
//! - **Filing.** A binder is filed under the newest scope on its identifier,
//!   with its name and its marks. For a definition, the ribs of splicing
//!   forms are left out. If no scope is left, it goes into the namespace
//!   whose code is being expanded, which is the caller's to do.
//! - **Lookup.** From the newest scope of the identifier to the oldest: at
//!   each, the binder filed there that has the identifier's name, and exactly
//!   the marks that the identifier has up to that scope. The first is the
//!   answer. If there is none, the identifier's home has it, or nothing.
//!
//! **The table is by name first,** since most names are bound nowhere but in
//! a namespace, and a lookup of one ends here with no walk. The binders of a
//! name are in the order of their scopes. So a lookup goes down two sorted
//! lists at once, the identifier's scopes and the name's binders, and is done
//! when either ends: code that stands inside a thousand forms looks no further
//! out than the outermost binder of the name.
//!
//! **What a name is bound to is a word that this table does not read**: the
//! expander's, a fixnum for a local variable and a macro for a keyword.
//!
//! **Liveness.** A binder lives as long as something live carries its scope:
//! nothing else can find it. What it is bound to may be a macro that holds
//! the only identifiers with that scope, so the table is no root. A marking
//! keeps a binder's word once it has come to its scope (`walks::ScopeWatch`,
//! as it does for an introduced definition of today's expander), and
//! [`BinderTable::release`] drops the binders whose scope it never came to.
//! Names are Rust strings, because the symbols of the heap are weak.
//!
//! **Charge** (M3). The lists and their index are external bytes. A name's
//! text is charged with its list.

use std::mem::size_of;
use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::ExternalBytes;
use super::syntax_sets::{SetId, SetTable};
use crate::environment::hash_table_bytes;
use crate::scope::ScopeId;
use crate::tagged_value::TaggedValue;

/// Where a binder is filed, its name apart: under its newest scope, with its
/// marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Address {
    scope: ScopeId,
    marks: SetId,
}

impl Address {
    /// That of a binder at `scopes`, or `None` for one that goes into the
    /// namespace. `definition` leaves out the ribs of splicing forms.
    pub(crate) fn of(sets: &SetTable, scopes: SetId, definition: bool) -> Option<Self> {
        let (_, newest) = sets
            .newest_first(scopes)
            .find(|(_, scope)| !(definition && scope.is_splicing_rib()))?;
        Some(Address {
            scope: newest.id(),
            marks: sets.marks(scopes),
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct Binder {
    at: Address,
    binding: TaggedValue,
}

/// One heap's binders. See the [module docs](self).
#[derive(Debug)]
pub(crate) struct BinderTable {
    /// The binders of each name, the one of the oldest scope first. No list
    /// is empty.
    names: FxHashMap<Rc<str>, Vec<Binder>>,
    /// The bytes of the lists and the names.
    held: usize,
    charged: usize,
    account: ExternalBytes,
}

/// What a name's list holds outside the index.
fn list_bytes(name: &str, list: &Vec<Binder>) -> usize {
    // The text after the two counts of its `Rc`.
    name.len() + 2 * size_of::<usize>() + list.capacity() * size_of::<Binder>()
}

impl BinderTable {
    pub(crate) fn new(account: ExternalBytes) -> Self {
        Self {
            names: FxHashMap::default(),
            held: 0,
            charged: 0,
            account,
        }
    }

    /// File a binder of `name` at `at`, for `binding`, and answer what one
    /// filed there before was bound to, which it takes the place of.
    pub(crate) fn file(
        &mut self,
        name: &str,
        at: Address,
        binding: TaggedValue,
    ) -> Option<TaggedValue> {
        if !self.names.contains_key(name) {
            self.held += list_bytes(name, &Vec::new());
            self.names.insert(name.into(), Vec::new());
        }
        let list = self.names.get_mut(name).expect("just made");
        let before = list_bytes(name, list);
        let end = list.partition_point(|binder| binder.at.scope <= at.scope);
        let same_scope = list[..end].iter_mut().rev();
        let old = (same_scope.take_while(|binder| binder.at.scope == at.scope))
            .find(|binder| binder.at == at)
            .map(|binder| std::mem::replace(&mut binder.binding, binding));
        if old.is_none() {
            list.insert(end, Binder { at, binding });
        }
        self.held += list_bytes(name, list) - before;
        self.settle_charge();
        old
    }

    /// What `name` with `scopes` is bound to, by the rule, or `None` where it
    /// is up to its home.
    #[inline]
    pub(crate) fn resolve(
        &self,
        sets: &SetTable,
        name: &str,
        scopes: SetId,
    ) -> Option<TaggedValue> {
        let mut list = self.names.get(name)?.as_slice();
        for (set, newest) in sets.newest_first(scopes) {
            // The binders filed under this scope or an older one.
            let end = list.partition_point(|binder| binder.at.scope <= newest.id());
            list = &list[..end];
            let last = list.last()?;
            if last.at.scope == newest.id() {
                let scope = newest.id();
                let marks = sets.marks(set);
                if let Some(binding) = filed(list, Address { scope, marks }) {
                    return Some(binding);
                }
            }
        }
        None
    }

    /// Whether nothing is filed.
    pub(crate) fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// How many binders there are.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.names.values().map(Vec::len).sum()
    }

    /// Each binder's scope and what it is bound to.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (ScopeId, TaggedValue)> {
        let binders = self.names.values().flatten();
        binders.map(|binder| (binder.at.scope, binder.binding))
    }

    /// After a marking: drop each binder that nothing can find, whose scope
    /// is not `carried`, and hand `keep` the marks of every other, a set that
    /// the sweep has to leave for it.
    ///
    /// The marks are kept so that their id stays theirs. It does not count as
    /// carrying them: a definition that a macro introduced is filed under its
    /// step's mark, and would keep itself.
    pub(crate) fn release(
        &mut self,
        mut carried: impl FnMut(ScopeId) -> bool,
        mut keep: impl FnMut(SetId),
    ) {
        let mut held = 0;
        self.names.retain(|name, list| {
            list.retain(|binder| {
                let stays = carried(binder.at.scope);
                if stays {
                    keep(binder.at.marks);
                }
                stays
            });
            if list.capacity() > (list.len() * 4).max(16) {
                list.shrink_to(list.len() * 2);
            }
            let stays = !list.is_empty();
            if stays {
                held += list_bytes(name, list);
            }
            stays
        });
        self.held = held;
        if self.names.is_empty() {
            self.names = FxHashMap::default();
        } else if self.names.capacity() > (self.names.len() * 4).max(64) {
            self.names.shrink_to(self.names.len() * 2);
        }
        self.settle_charge();
    }

    fn settle_charge(&mut self) {
        let index = hash_table_bytes::<Rc<str>, Vec<Binder>>(self.names.capacity());
        let bytes = self.held + index;
        self.account.settle(&mut self.charged, bytes);
    }

    #[cfg(test)]
    pub(crate) fn charged(&self) -> usize {
        self.charged
    }
}

/// What the binder at `at` is bound to, of `list`, which has none of a newer
/// scope, or is whole.
#[inline]
fn filed(list: &[Binder], at: Address) -> Option<TaggedValue> {
    let end = list.partition_point(|binder| binder.at.scope <= at.scope);
    let same_scope = list[..end].iter().rev();
    (same_scope.take_while(|binder| binder.at.scope == at.scope))
        .find(|binder| binder.at.marks == at.marks)
        .map(|binder| binder.binding)
}
