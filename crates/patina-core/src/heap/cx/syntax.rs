//! What the expander of `syntax-case` does with syntax objects and binders
//! (#1640, `PRD/macro/SYNTAX_CASE_DESIGN.md`): the rules of "Syntax Objects"
//! and of "The rule", as operations on a context. The expander is
//! `patina-frontend`'s `expander`, which stands beside the one in use.
//!
//! A [`Syntax`] is a datum with what wraps it, held in Rust. The expander goes
//! down a form with these and makes no object for a part that it only looks
//! at. [`Cx::alloc_syntax`] makes the object a program sees, and
//! [`Cx::syntax`] reads one.
//!
//! **A change is made to the outside alone** ([`Cx::with_scope`]), and waits
//! there for the parts ([`Cx::syntax_part`]). So a macro step costs the same
//! over a deep form as over a flat one.

use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;

use super::Cx;
use crate::environment::BindingLocation;
use crate::error::SourceLocation;
use crate::heap::SyntaxTables;
use crate::heap::binders::Address;
use crate::heap::block_syntax::SyntaxData;
use crate::heap::documents::SourceId;
use crate::heap::handles::Owned;
use crate::heap::syntax_sets::SetId;
use crate::scope::{Scope, ScopeId, ScopeSet};
use crate::tagged_value::TaggedValue;
use crate::value::Value;

/// Where a name without a binder is looked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home<'gc> {
    /// In the namespace of this mutable specifier ([`Cx::mutable_specifier`]).
    Namespace(Value<'gc>),
    /// Nowhere: what `datum->syntax` and the primitives make of no syntax
    /// object's.
    Nowhere,
    /// What a transformer returned raw. A symbol there came from no syntax
    /// object, which is an error.
    Bare,
}

/// A datum with its scopes, its home, the change that its parts have yet to
/// get, and its location. Branded with its context's lifetime, so it cannot
/// outlive the context, beneath which nothing collects: no table entry it
/// names is freed while it lives. Raw (`docs/README.md`), as are the methods
/// that name it: the expander's plumbing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Syntax<'gc> {
    data: SyntaxData,
    /// Invariant in `'gc`, as [`Cx`]'s brand is.
    brand: PhantomData<fn(&'gc ()) -> &'gc ()>,
}

/// What an identifier means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Meaning<'gc> {
    /// What its binder was filed for.
    Binder(Value<'gc>),
    /// Its name's binding in its home.
    Home(BindingLocation),
}

/// Where [`Cx::file_binder`] filed one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filed<'gc> {
    /// At a place where nothing was filed.
    New,
    /// In the place of one that was filed for this.
    Over(Value<'gc>),
    /// Nowhere: its identifier has no scope to file it under, so it goes into
    /// the namespace whose code is being expanded.
    Namespace,
}

const NOWHERE: TaggedValue = TaggedValue::FALSE;
const BARE: TaggedValue = TaggedValue::NULL;

impl<'gc> Syntax<'gc> {
    /// Its datum: a symbol if it is an identifier; a pair or a vector, whose
    /// elements [`Cx::syntax_part`] reads; or something else, which nothing
    /// wraps.
    #[inline]
    pub fn datum(&self) -> Value<'gc> {
        // SAFETY: a context made this view out of its heap's words, and
        // nothing collects for as long as the view lives (`brand`).
        unsafe { Value::from_tagged(self.data.datum) }
    }

    /// Where its name is looked up, if it is an identifier without a binder.
    #[inline]
    pub fn home(&self) -> Home<'gc> {
        match self.data.home {
            NOWHERE => Home::Nowhere,
            BARE => Home::Bare,
            // SAFETY: as `datum`'s.
            specifier => Home::Namespace(unsafe { Value::from_tagged(specifier) }),
        }
    }

    /// The same with another home, for who wants its name and its scopes and
    /// no more, and so would keep a namespace for nothing.
    pub fn at_home(self, home: Home<'gc>) -> Self {
        Self::with(SyntaxData {
            home: match home {
                Home::Namespace(specifier) => specifier.tagged(),
                Home::Nowhere => NOWHERE,
                Home::Bare => BARE,
            },
            ..self.data
        })
    }

    fn with(data: SyntaxData) -> Self {
        Self {
            data,
            brand: PhantomData,
        }
    }
}

impl<'gc> Cx<'gc> {
    /// `datum` as code of `home`, with no scope on it. What is wrapped in it
    /// stays as it is.
    pub fn wrap_syntax(&self, datum: Value<'gc>, home: Home<'gc>) -> Syntax<'gc> {
        if let Home::Namespace(specifier) = home {
            debug_assert!(self.get_environment_specifier(specifier).is_some());
        }
        let outside = Syntax::with(SyntaxData {
            datum: datum.tagged(),
            home: NOWHERE,
            scopes: SetId::EMPTY,
            pending: SetId::EMPTY,
            source: SourceId::NONE,
        });
        self.syntax_part(&outside.at_home(home), datum)
    }

    /// `datum` with the scopes and the home of `like`, and no change to come:
    /// what is wrapped in it stays as it is. That is `datum->syntax`, and with
    /// the end of its step on it, the template of a macro.
    /// [`Cx::syntax_part`] would give the datum what is still to come to the
    /// parts of `like` too, so that an end put on it later meets its start
    /// again, and what is wrapped in the datum would get the scopes.
    pub fn wrap_syntax_as(&self, datum: Value<'gc>, like: &Syntax<'gc>) -> Syntax<'gc> {
        let outside = Syntax::with(SyntaxData {
            datum: datum.tagged(),
            pending: SetId::EMPTY,
            source: SourceId::NONE,
            ..like.data
        });
        self.syntax_part(&outside, datum)
    }

    /// What the syntax object `value` holds, or `None` if it is none.
    #[inline]
    pub fn syntax(&self, value: Value<'gc>) -> Option<Syntax<'gc>> {
        self.heap().syntax_data(value.tagged()).map(Syntax::with)
    }

    /// The name of the syntax object `value`, if it is an identifier.
    pub fn syntax_name(&self, value: Value<'gc>) -> Option<&str> {
        self.heap().syntax_name(value.tagged())
    }

    /// An object of `syntax`. What nothing wraps, a number or a string or
    /// `()`, stays itself.
    pub fn alloc_syntax(&self, syntax: &Syntax<'gc>) -> Value<'gc> {
        let datum = syntax.datum();
        if !self.is_wrapped(datum) {
            return datum;
        }
        let object = self.heap().alloc_syntax_data(syntax.data);
        self.brand(object)
    }

    /// A handle on an object of `syntax`, for an expander that waits while the
    /// program's code runs. Whatever its datum is, the object has its scopes
    /// and its home.
    pub fn hold_syntax(&self, syntax: &Syntax<'gc>) -> Owned {
        self.heap().hold(self.heap().alloc_syntax_data(syntax.data))
    }

    /// What [`Cx::hold_syntax`] made `handle` of.
    ///
    /// # Panics
    ///
    /// On a handle on anything else, and as [`Cx::held`] does.
    pub fn held_syntax(&self, handle: &Owned) -> Syntax<'gc> {
        self.syntax(self.held(handle))
            .expect("a handle on a syntax object")
    }

    /// Whether `datum` has a part that is a name, or may be one.
    #[inline]
    fn is_wrapped(&self, datum: Value<'gc>) -> bool {
        let datum = datum.tagged();
        datum.is_pair() || datum.is_vector() || datum.is_symbol_word()
    }

    /// `part`, an element of the pair or vector that `outside` is, with what
    /// it gets from `outside`.
    ///
    /// Data that nobody wrapped is as its surroundings are: of the same
    /// scopes and home, and with the same change to come. So is a name as the
    /// reader makes it, which keeps its location. What is wrapped has its own
    /// scopes and home, and gets the change.
    #[inline]
    pub fn syntax_part(&self, outside: &Syntax<'gc>, part: Value<'gc>) -> Syntax<'gc> {
        let heap = self.heap();
        let word = part.tagged();
        if let Some(own) = heap.syntax_data(word) {
            let pending = outside.data.pending;
            if pending == SetId::EMPTY {
                return Syntax::with(own);
            }
            return heap.syntax.with_mut(|SyntaxTables { sets, .. }| {
                Syntax::with(SyntaxData {
                    scopes: sets.with_all(own.scopes, pending),
                    pending: sets.with_all(own.pending, pending),
                    ..own
                })
            });
        }
        let (datum, source) = match heap.identifier(word) {
            Some(read) => {
                debug_assert!(
                    !read.relinked && read.scopes == crate::heap::scope_sets::ScopeSetId::EMPTY,
                    "an identifier of the old expander's in a syntax object"
                );
                (read.name, read.source)
            }
            None => (word, SourceId::NONE),
        };
        Syntax::with(SyntaxData {
            datum,
            source,
            ..outside.data
        })
    }

    /// `syntax` with `scope` on it, which its parts get when they are read. An
    /// end takes its own start off.
    #[inline]
    pub fn with_scope(&self, syntax: &Syntax<'gc>, scope: Scope) -> Syntax<'gc> {
        let SyntaxData {
            scopes, pending, ..
        } = syntax.data;
        self.heap().syntax.with_mut(|SyntaxTables { sets, .. }| {
            Syntax::with(SyntaxData {
                scopes: sets.with(scopes, scope),
                pending: sets.with(pending, scope),
                ..syntax.data
            })
        })
    }

    /// Where `syntax` was read: an identifier's own place, or a list's, which
    /// the identifier at its head has.
    pub fn syntax_source(&self, syntax: &Syntax<'gc>) -> Option<SourceLocation> {
        let heap = self.heap();
        match syntax.data.source {
            SourceId::NONE => heap.source(syntax.data.datum),
            source => heap.documents.with(|table| table.location(source)),
        }
    }

    /// File a binder of the identifier `id`, for `binding`, which is the
    /// binding's identity: [`Cx::free_identifiers_equal`] takes two binders for
    /// one where they were filed for one value. A binder that stands in a
    /// `definition` is not filed under the rib of a splicing form.
    ///
    /// # Panics
    ///
    /// Where `id` is no identifier.
    pub fn file_binder(
        &self,
        id: &Syntax<'gc>,
        definition: bool,
        binding: Value<'gc>,
    ) -> Filed<'gc> {
        let name = self.identifier_name(id);
        let scopes = id.data.scopes;
        let over = (self.heap().syntax).with_mut(|SyntaxTables { sets, binders }| {
            let at = Address::of(sets, scopes, definition)?;
            Some(binders.file(name, at, binding.tagged()))
        });
        match over {
            None => Filed::Namespace,
            Some(None) => Filed::New,
            Some(Some(old)) => Filed::Over(self.brand(old)),
        }
    }

    /// What the identifier `id` means, or `None` if it is not bound: what the
    /// binder it finds was filed for, or its name in its home.
    ///
    /// # Panics
    ///
    /// Where `id` is no identifier.
    pub fn resolve_syntax(&self, id: &Syntax<'gc>) -> Option<Meaning<'gc>> {
        let name = self.identifier_name(id);
        let binder = (self.heap().syntax)
            .with(|SyntaxTables { sets, binders }| binders.resolve(sets, name, id.data.scopes));
        if let Some(binding) = binder {
            return Some(Meaning::Binder(self.brand(binding)));
        }
        let Home::Namespace(specifier) = id.home() else {
            return None;
        };
        let (namespace, _) = self.get_environment_specifier(specifier)?;
        namespace
            .binding_location(self.heap, name)
            .map(Meaning::Home)
    }

    /// `bound-identifier=?`: whether a binder of the one binds the other
    /// where both stand in its reach: their names are the same and their marks
    /// are.
    ///
    /// # Panics
    ///
    /// Where either is no identifier.
    pub fn bound_identifiers_equal(&self, a: &Syntax<'gc>, b: &Syntax<'gc>) -> bool {
        self.identifier_name(a) == self.identifier_name(b)
            && (self.heap().syntax).with(|SyntaxTables { sets, .. }| {
                sets.marks(a.data.scopes) == sets.marks(b.data.scopes)
            })
    }

    /// `free-identifier=?`: whether both mean the same binding, or neither is
    /// bound and their names are the same.
    ///
    /// # Panics
    ///
    /// Where either is no identifier.
    pub fn free_identifiers_equal(&self, a: &Syntax<'gc>, b: &Syntax<'gc>) -> bool {
        match (self.resolve_syntax(a), self.resolve_syntax(b)) {
            (None, None) => self.identifier_name(a) == self.identifier_name(b),
            (a, b) => a == b,
        }
    }

    /// The name of `syntax`, if it is an identifier.
    #[inline]
    pub fn identifier_in(&self, syntax: &Syntax<'gc>) -> Option<&'gc str> {
        if syntax.data.home == BARE || !syntax.data.datum.is_symbol_word() {
            return None;
        }
        self.heap().get_symbol_name(syntax.data.datum)
    }

    /// What the binder that the identifier `id` finds was filed for, or `None`
    /// where its home has the answer: the first half of
    /// [`Cx::resolve_syntax`], for an expander that knows more of a name in
    /// its home than the home does, such as what the form it is in defines.
    ///
    /// # Panics
    ///
    /// Where `id` is no identifier.
    #[inline]
    pub fn binder_of(&self, id: &Syntax<'gc>) -> Option<Value<'gc>> {
        let name = self.identifier_name(id);
        let binder = (self.heap().syntax)
            .with(|SyntaxTables { sets, binders }| binders.resolve(sets, name, id.data.scopes));
        binder.map(|binding| self.brand(binding))
    }

    /// The marks on `syntax`, as a set of today's kind. A top-level definition
    /// that a macro introduced is known by its name and these: the newest is
    /// the end of the step that made it, which everything that can refer to it
    /// carries too (`introduced.rs`).
    pub fn marks_of(&self, syntax: &Syntax<'gc>) -> ScopeSet {
        (self.heap().syntax).with(|SyntaxTables { sets, .. }| {
            let marks = sets.newest_first(sets.marks(syntax.data.scopes));
            marks.map(|(_, mark)| mark.id()).collect()
        })
    }

    /// The step that made `syntax`, by its end: the newest mark, or `None`
    /// for what the program wrote.
    pub fn made_by(&self, syntax: &Syntax<'gc>) -> Option<ScopeId> {
        (self.heap().syntax).with(|SyntaxTables { sets, .. }| {
            let mut marks = sets.newest_first(sets.marks(syntax.data.scopes));
            marks.next().map(|(_, mark)| mark.id())
        })
    }

    /// The elements of the list that `syntax` is, and what stands after the
    /// last: `()`, or the tail of a dotted one. Of anything else, no element
    /// and itself. `None` for a list that comes back to itself.
    pub fn syntax_spine(&self, syntax: &Syntax<'gc>) -> Option<(Vec<Syntax<'gc>>, Syntax<'gc>)> {
        let mut elements = Vec::new();
        let mut rest = *syntax;
        // Brent's: a pair that is met again once the distance has grown past
        // the length of the cycle.
        let (mut met, mut until) = (None, 64);
        while let Some((car, cdr)) = self.try_pair(rest.datum()) {
            elements.push(self.syntax_part(&rest, car));
            rest = self.syntax_part(&rest, cdr);
            if met == Some(rest.datum()) && rest.datum().is_pair() {
                return None;
            }
            if elements.len() == until {
                met = Some(rest.datum());
                until *= 2;
            }
        }
        Some((elements, rest))
    }

    /// `root` as data, without what wraps it or a part of it: `syntax->datum`.
    /// Shared and circular parts stay so. What holds no syntax is not copied.
    /// `stripped` has the copies that were made, for one datum that is quoted
    /// twice in a form to stay one.
    pub fn strip_syntax(
        &self,
        root: Value<'gc>,
        stripped: &mut HashMap<Value<'gc>, Value<'gc>>,
    ) -> Value<'gc> {
        let root = self.datum_in(root);
        // What was copied before has all its parts copied.
        let compound = |value: Value<'gc>| value.is_pair() || value.is_vector();
        if !compound(root) || stripped.contains_key(&root) {
            return stripped.get(&root).copied().unwrap_or(root);
        }
        let mut parents = HashMap::<Value<'gc>, Vec<Value<'gc>>>::new();
        let mut seen = HashSet::from([root]);
        let mut pending = vec![root];
        let mut changed = Vec::new();
        while let Some(outer) = pending.pop() {
            let mut holds_syntax = false;
            let mut part = |part: Value<'gc>| {
                let datum = self.datum_in(part);
                holds_syntax |= datum != part || stripped.contains_key(&datum);
                if compound(datum) && !stripped.contains_key(&datum) {
                    parents.entry(datum).or_default().push(outer);
                    if seen.insert(datum) {
                        pending.push(datum);
                    }
                }
            };
            if let Some((car, cdr)) = self.try_pair(outer) {
                part(car);
                part(cdr);
            } else {
                self.vector_elements(outer).iter().for_each(part);
            }
            if holds_syntax {
                changed.push(outer);
            }
        }
        let mut copies = Vec::new();
        while let Some(outer) = changed.pop() {
            if stripped.contains_key(&outer) {
                continue;
            }
            let copy = match outer.is_pair() {
                true => self.alloc_pair(Value::UNSPECIFIED, Value::NULL),
                false => self.alloc_vector_fill(self.vector_len(outer), Value::UNSPECIFIED),
            };
            stripped.insert(outer, copy);
            copies.push((outer, copy));
            changed.extend(parents.get(&outer).into_iter().flatten());
        }
        let data = |part: Value<'gc>| {
            let datum = self.datum_in(part);
            stripped.get(&datum).copied().unwrap_or(datum)
        };
        for (outer, copy) in copies {
            if let Some((car, cdr)) = self.try_pair(outer) {
                self.set_car(copy, data(car));
                self.set_cdr(copy, data(cdr));
            } else {
                for i in 0..self.vector_len(outer) {
                    self.vector_set(copy, i, data(self.vector_ref(outer, i)));
                }
            }
        }
        data(root)
    }

    /// What `value` wraps, if it is a syntax object or a name as the reader
    /// makes it, and itself if not.
    #[inline]
    fn datum_in(&self, value: Value<'gc>) -> Value<'gc> {
        let heap = self.heap();
        let word = value.tagged();
        if let Some(data) = heap.syntax_data(word) {
            return self.brand(data.datum);
        }
        heap.identifier(word)
            .map_or(value, |data| self.brand(data.name))
    }

    #[inline]
    fn identifier_name(&self, id: &Syntax<'gc>) -> &'gc str {
        debug_assert!(
            id.home() != Home::Bare,
            "a symbol that no syntax object holds"
        );
        let name = self.heap().get_symbol_name(id.data.datum);
        name.expect("an identifier")
    }
}

#[cfg(test)]
mod tests;
