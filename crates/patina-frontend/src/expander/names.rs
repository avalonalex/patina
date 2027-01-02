//! What names mean, and how code names a variable.
//!
//! An identifier asks the binder table first, and then its home
//! (`PRD/macro/SYNTAX_CASE_DESIGN.md`, "The rule"). A binder is filed for one
//! of these:
//!
//! - a fixnum: a local variable, which has that number for good;
//! - a macro's object: a keyword;
//! - a pair of a namespace's specifier and an identifier: a definition that a
//!   macro introduced at top level. The namespace has it, be it a variable or
//!   a keyword, under the identifier's name and marks, since the name alone
//!   leads to no such definition.
//!
//! A namespace has a keyword at once, and a variable when its definition runs.
//! The form that is being expanded knows better: what it defines as a variable
//! is one for the rest of it (`Declarations::declares`, [`Names::variables`]).
//!
//! The backends get today's code (`patina_core::CoreExpr`), which has names
//! with scopes. A local variable has one scope there, its number. So each name
//! has one thing it can mean, whatever the backends do to find it.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use patina_core::scope_trace::{self, Op, Outcome};
use patina_core::{
    BindingLocation, CoreForm, Cx, Environment, Filed, Home, Link, NamespaceView, RelinkTarget,
    ScopeId, ScopeSet, Syntax, Value,
};
use patina_macros::syntax_rules::Meanings;
use rustc_hash::FxHashMap;

use crate::desugarer::declarations::Declarations;
use crate::desugarer::{DesugarError, Desugarer, FormCx, LibraryLink, Result};

/// What an identifier means.
#[derive(Clone, Copy)]
pub(super) enum Meant<'gc> {
    Core(CoreForm),
    Macro(Value<'gc>),
    /// A local variable, by its number.
    Local(ScopeId),
    /// A definition that a macro introduced: what its binder was filed for.
    Introduced(Value<'gc>),
    /// A variable of its home, if that has one of the name.
    Variable,
}

/// What `free-identifier=?` compares: where the binding of a name is.
#[derive(PartialEq, Eq)]
enum Binding<'gc> {
    /// What a binder was filed for, or a keyword.
    Filed(Value<'gc>),
    /// Of the namespace that is being expanded, and defined by this form.
    Declared(&'gc str),
    At(BindingLocation),
    None(&'gc str),
}

/// A variable as code names it.
pub(super) struct Reference {
    pub(super) name: Rc<str>,
    pub(super) scopes: ScopeSet,
    pub(super) link: Option<Link>,
}

pub(super) struct Names<'a, 'gc> {
    /// The namespace whose code is being expanded, and its specifier.
    env: &'a Rc<Environment>,
    home: Value<'gc>,
    declarations: &'a RefCell<Declarations>,
    /// The variables that this form defines and that a macro introduced, each
    /// by what its binder was filed for.
    variables: RefCell<HashSet<Value<'gc>>>,
    /// The namespaces of the other specifiers that were met.
    others: RefCell<Vec<(Value<'gc>, Rc<Environment>)>>,
    /// The links that this form has for variables of other namespaces, and how
    /// each was found, by their specifier and name, or by what
    /// [`Meant::Introduced`] has twice.
    links: RefCell<FxHashMap<(Value<'gc>, Value<'gc>), LibraryLink>>,
}

/// Tell the scope trace what `id` is bound at, as code has it: a variable of a
/// procedure at its number, and a definition that a macro introduced at its
/// marks. Of a keyword that only this expander knows it is its marks too.
pub(super) fn trace_binder<'gc>(cx: &Cx<'gc>, id: &Syntax<'gc>, scopes: &ScopeSet) {
    if scope_trace::enabled() {
        let name = cx.identifier_in(id).expect("an identifier");
        scope_trace::bind(name, scopes, false);
    }
}

impl<'a, 'gc> Names<'a, 'gc> {
    pub(super) fn new(outer: &'a Desugarer<'_>, home: Value<'gc>) -> Self {
        Names {
            env: outer.env(),
            home,
            declarations: &outer.declarations,
            variables: RefCell::default(),
            others: RefCell::default(),
            links: RefCell::default(),
        }
    }

    /// The namespace of the specifier `home`.
    fn namespace(&self, cx: &Cx<'gc>, home: Value<'gc>) -> Rc<Environment> {
        if home == self.home {
            return Rc::clone(self.env);
        }
        let mut others = self.others.borrow_mut();
        if let Some((_, env)) = others.iter().find(|(known, _)| *known == home) {
            return Rc::clone(env);
        }
        let (env, _) = (cx.get_environment_specifier(home))
            .expect("the home of an identifier is a namespace's specifier");
        others.push((home, Rc::clone(&env)));
        env
    }

    pub(super) fn meaning(&self, cx: &Cx<'gc>, id: &Syntax<'gc>) -> Meant<'gc> {
        let keyword = |value: Value<'gc>| match cx.get_core_syntax(value) {
            Some(form) => Some(Meant::Core(form)),
            None => cx.is_macro(value).then_some(Meant::Macro(value)),
        };
        if let Some(binding) = cx.binder_of(id) {
            return if let Some(number) = binding.tagged().as_fixnum() {
                Meant::Local(ScopeId(number as usize))
            } else if binding.is_pair() {
                let keyword = self.introduced_keyword(cx, binding).and_then(keyword);
                keyword.unwrap_or(Meant::Introduced(binding))
            } else {
                keyword(binding).expect("a binder is filed for a variable or a keyword")
            };
        }
        let (Home::Namespace(home), Some(name)) = (id.home(), cx.identifier_in(id)) else {
            return Meant::Variable;
        };
        let value = if home != self.home {
            cx.lookup(&self.namespace(cx, home), name)
        } else if self.declarations.borrow().declares(name) {
            None
        } else {
            cx.lookup(self.env, name)
        };
        value.and_then(keyword).unwrap_or(Meant::Variable)
    }

    /// What `id` means, which is a form or its head. The scope trace is told
    /// of a keyword here, and of a variable by [`Names::reference`].
    pub(super) fn head(&self, cx: &Cx<'gc>, id: &Syntax<'gc>) -> Meant<'gc> {
        let meant = self.meaning(cx, id);
        if scope_trace::enabled()
            && let Meant::Core(_) | Meant::Macro(_) = meant
        {
            let name = cx.identifier_in(id).expect("an identifier");
            let (candidates, outcome) = match cx.binder_of(id) {
                Some(_) => (1, Outcome::Scoped),
                None => (0, Outcome::ByName),
            };
            let marks = cx.marks_of(id);
            scope_trace::resolve(name, &marks, candidates, None, Op::Get, outcome);
        }
        meant
    }

    /// What `definition`, which a macro introduced, is a pair of.
    fn introduced(&self, cx: &Cx<'gc>, definition: Value<'gc>) -> (Value<'gc>, &'gc str, ScopeSet) {
        let (home, id) = cx.get_pair(definition);
        let id = cx.syntax(id).expect("the identifier it was filed with");
        let name = cx.identifier_in(&id).expect("an identifier");
        (home, name, cx.marks_of(&id))
    }

    /// What `definition`, which a macro introduced, is now if it is no variable
    /// of this form.
    fn introduced_keyword(&self, cx: &Cx<'gc>, definition: Value<'gc>) -> Option<Value<'gc>> {
        if self.variables.borrow().contains(&definition) {
            return None;
        }
        self.introduced_value(cx, definition)
    }

    /// What the namespace has for `definition`, which a macro introduced.
    fn introduced_value(&self, cx: &Cx<'gc>, definition: Value<'gc>) -> Option<Value<'gc>> {
        let (home, name, marks) = self.introduced(cx, definition);
        let env = self.namespace(cx, home);
        // An outer macro can have introduced the same name, which is not this.
        let itself = cx.scoped_binding_of(NamespaceView::of(&env), name, &marks);
        let (value, _) = cx.resolve_with_scopes(&env, name, &marks);
        value.filter(|_| itself.as_ref() == Some(&marks))
    }

    /// Whether `id` is one of [`Names::variables`].
    pub(super) fn is_introduced_variable(&self, cx: &Cx<'gc>, id: &Syntax<'gc>) -> bool {
        let definition = cx.binder_of(id);
        definition.is_some_and(|definition| self.variables.borrow().contains(&definition))
    }

    /// Those of [`Names::variables`] whose names the namespace has as keywords.
    /// It knows the others to be variables, or to be nothing.
    pub(super) fn variables_over_keywords(&self, cx: &Cx<'gc>) -> Vec<Value<'gc>> {
        let keyword = |one: &Value<'gc>| {
            let value = self.introduced_value(cx, *one);
            value.is_some_and(|value| cx.is_macro(value) || cx.get_core_syntax(value).is_some())
        };
        let variables = self.variables.borrow();
        variables.iter().copied().filter(keyword).collect()
    }

    /// Know `variables`, of an earlier [`Names::variables_over_keywords`].
    pub(super) fn know_variables(&self, variables: impl Iterator<Item = Value<'gc>>) {
        self.variables.borrow_mut().extend(variables);
    }

    /// File a definition of `id`, which a macro introduced at top level, as a
    /// variable or as the keyword that `object` is.
    pub(super) fn introduce(&self, cx: &Cx<'gc>, id: &Syntax<'gc>, object: Option<Value<'gc>>) {
        // Its own home would keep the namespace of the library that wrote it.
        let named = cx.alloc_syntax(&id.at_home(Home::Namespace(self.home)));
        let mut definition = cx.alloc_pair(self.home, named);
        if let Filed::Over(older) = cx.file_binder(id, true, definition)
            && older.is_pair()
        {
            cx.file_binder(id, true, older);
            definition = older;
        }
        let Some(object) = object else {
            self.variables.borrow_mut().insert(definition);
            trace_binder(cx, id, &cx.marks_of(id));
            return;
        };
        self.variables.borrow_mut().remove(&definition);
        let (name, marks) = (cx.identifier_in(id), cx.marks_of(id));
        let here = NamespaceView::of(self.env);
        cx.define_with_scopes(here, name.expect("an identifier"), marks, object);
    }

    fn binding(&self, cx: &Cx<'gc>, id: &Syntax<'gc>) -> Binding<'gc> {
        if let Some(binding) = cx.binder_of(id) {
            return Binding::Filed(binding);
        }
        let name = cx.identifier_in(id).expect("an identifier");
        let Home::Namespace(home) = id.home() else {
            return Binding::None(name);
        };
        if home == self.home && self.declarations.borrow().declares(name) {
            return Binding::Declared(name);
        }
        let env = self.namespace(cx, home);
        // A keyword is the same one wherever it is: a host can give it a
        // second name.
        if let Some(value) = cx.lookup(&env, name)
            && (cx.is_macro(value) || cx.get_core_syntax(value).is_some())
        {
            return Binding::Filed(value);
        }
        let location = cx.binding_location(NamespaceView::of(&env), name);
        location.map_or(Binding::None(name), Binding::At)
    }

    /// How code names the variable `id`, which means `meant`, to read it or to
    /// assign it.
    pub(super) fn reference(
        &self,
        cx: &FormCx<'_, 'gc>,
        id: &Syntax<'gc>,
        meant: Meant<'gc>,
        op: Op,
    ) -> Result<Reference> {
        let name = cx.identifier_in(id).expect("an identifier");
        let trace = |picked: Option<&ScopeSet>, outcome| {
            if scope_trace::enabled() {
                let candidates = usize::from(picked.is_some());
                scope_trace::resolve(name, &cx.marks_of(id), candidates, picked, op, outcome);
            }
        };
        let by_name = || Reference {
            name: name.into(),
            scopes: ScopeSet::new(),
            link: None,
        };
        let keyword = |what: &str| {
            Err(DesugarError::InvalidSyntax(format!(
                "invalid use of syntax as a value: `{name}` is {what}"
            )))
        };
        let unbound = || (cx.literals.add_link(cx.unbound_link()), Outcome::Nowhere);
        let link = match meant {
            Meant::Core(_) => return keyword("a syntactic keyword"),
            Meant::Macro(_) => return keyword("a macro"),
            Meant::Local(number) => {
                let scopes = ScopeSet::singleton(number);
                trace(Some(&scopes), Outcome::Scoped);
                return Ok(Reference {
                    scopes,
                    ..by_name()
                });
            }
            Meant::Introduced(definition) => {
                let (home, name, marks) = self.introduced(cx, definition);
                if home == self.home {
                    trace(Some(&marks), Outcome::Scoped);
                    return Ok(Reference {
                        scopes: marks,
                        ..by_name()
                    });
                }
                self.link(definition, definition, || {
                    let env = self.namespace(cx, home);
                    let there = NamespaceView::of(&env);
                    let link = (cx.introduced_definition(there, name, &marks)).and_then(|found| {
                        cx.relink_link(there, name, RelinkTarget::Introduced(&found))
                    });
                    Some(match link {
                        Some(link) => (cx.literals.add_link(link), Outcome::EarlyLink),
                        None => unbound(),
                    })
                })
            }
            Meant::Variable => match id.home() {
                Home::Namespace(home) if home == self.home => {
                    trace(None, Outcome::ByName);
                    return Ok(by_name());
                }
                Home::Namespace(home) => self.link(home, id.datum(), || {
                    let env = self.namespace(cx, home);
                    // What a library does not bind stays unbound. But one that
                    // the program around a host's namespace does not bind can
                    // be defined later, and is found by its name then.
                    if env.root_id() == self.env.root_id()
                        && cx.binding_location(NamespaceView::of(&env), name).is_none()
                    {
                        return None;
                    }
                    Desugarer::library_link(name, &env, cx)
                }),
                _ => Some(unbound()),
            },
        };
        // Nor does a link name a frame's own variable. Only a host's
        // environment can be a frame here, and there the name serves.
        let Some((link, outcome)) = link else {
            trace(None, Outcome::ByName);
            return Ok(by_name());
        };
        // A name of another home came out of a macro, so it has a mark.
        let mut scopes = cx.marks_of(id);
        if scopes.is_empty() {
            scopes.add_scope(ScopeId::fresh());
        }
        trace(None, outcome);
        Ok(Reference {
            scopes,
            link: Some(link),
            ..by_name()
        })
    }

    fn link(
        &self,
        home: Value<'gc>,
        name: Value<'gc>,
        make: impl FnOnce() -> LibraryLink,
    ) -> LibraryLink {
        let known = self.links.borrow().get(&(home, name)).copied();
        known.unwrap_or_else(|| {
            let link = make();
            self.links.borrow_mut().insert((home, name), link);
            link
        })
    }

    /// Whether `id` names the procedure `apply`, whose calls are a form of
    /// their own for the backends: by what it is bound to, which is a
    /// primitive of this name (#443). The spelling is looked at first because
    /// it is cheap, and because one that is not `apply` is left alone today.
    pub(super) fn is_apply(&self, cx: &Cx<'gc>, id: &Syntax<'gc>, meant: Meant<'gc>) -> bool {
        const APPLY: &str = "apply";
        let (Meant::Variable, Some(APPLY)) = (meant, cx.identifier_in(id)) else {
            return false;
        };
        let Home::Namespace(home) = id.home() else {
            return false;
        };
        if home == self.home && self.declarations.borrow().declares(APPLY) {
            return false;
        }
        let value = cx.lookup(&self.namespace(cx, home), APPLY);
        (value.and_then(|value| cx.get_procedure(value))).is_some_and(|procedure| {
            matches!(
                procedure.as_ref(),
                patina_core::Procedure::Primitive { name: APPLY, .. }
            )
        })
    }
}

impl<'gc> Meanings<'gc> for Names<'_, 'gc> {
    fn core_form(&self, cx: &Cx<'gc>, id: &Syntax<'gc>) -> Option<CoreForm> {
        match self.meaning(cx, id) {
            Meant::Core(form) => Some(form),
            _ => None,
        }
    }

    fn same_binding(&self, cx: &Cx<'gc>, a: &Syntax<'gc>, b: &Syntax<'gc>) -> bool {
        self.binding(cx, a) == self.binding(cx, b)
    }
}
