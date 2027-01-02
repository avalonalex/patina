//! Variable declarations encountered while expanding one top-level form.
//!
//! A definition changes how subsequent identifiers expand before its value is
//! evaluated (#463). Keep that information in lookup-only environments: writing
//! placeholders into the program would destroy old values, detach imports, and
//! expose unfinished declarations to library initializers run during expansion.

use super::*;
use patina_core::BindingCell;

#[derive(Clone)]
struct Declaration {
    env: Rc<Environment>,
    name: Rc<str>,
    scopes: ScopeSet,
    /// The declaration's location, which every view of it imports: a free
    /// cell holding `UNSPECIFIED`, `Some` exactly when `scopes` is empty.
    /// A value of the context that desugars this form, made by `declare`
    /// beneath it. The form's `Declarations` drop with the form
    /// (`Desugarer::desugar_tagged`), and nothing collects beneath a
    /// context, so it is never held across a collection (#834).
    cell: Option<BindingCell>,
}

#[derive(Default, Clone)]
pub(crate) struct Declarations {
    bindings: Vec<Declaration>,
    views: FxHashMap<u64, Rc<Environment>>,
    /// What the new expander knows that the form defines in the namespace
    /// that it is expanded in (`crate::expander`), which asks for a name and
    /// needs no view.
    names: std::collections::HashSet<Rc<str>>,
}

impl Declarations {
    /// Declare `name` at `scopes` in `env`. An unscoped declaration gets a
    /// location of its own, a free cell the context allocates, which every
    /// view imports (#834); a scoped one is bound in each view under its
    /// scopes.
    pub fn declare(
        &mut self,
        env: Rc<Environment>,
        name: Rc<str>,
        scopes: ScopeSet,
        cx: &mut Cx<'_>,
    ) {
        self.forget(&env, &name, &scopes);
        let cell = scopes.is_empty().then(|| cx.new_declaration_cell());
        self.bindings.push(Declaration {
            env,
            name,
            scopes,
            cell,
        });
        self.views.clear();
    }

    pub fn forget(&mut self, env: &Environment, name: &str, scopes: &ScopeSet) {
        self.bindings.retain(|binding| {
            binding.env.env_id() != env.env_id()
                || binding.name.as_ref() != name
                || binding.scopes != *scopes
        });
        self.views.clear();
        if scopes.is_empty() {
            self.names.remove(name);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty() && self.names.is_empty()
    }

    /// The form defines the variable `name`.
    pub(crate) fn declare_name(&mut self, name: Rc<str>) {
        self.names.insert(name);
    }

    /// What `name` is, its namespace says again.
    pub(crate) fn forget_name(&mut self, name: &str) {
        self.names.remove(name);
    }

    /// The names that [`Declarations::declare_name`] was given, for a form
    /// that is expanded later to have them too ([`Declarations::put_names`]).
    pub(crate) fn take_names(&mut self) -> std::collections::HashSet<Rc<str>> {
        std::mem::take(&mut self.names)
    }

    pub(crate) fn put_names(&mut self, names: std::collections::HashSet<Rc<str>>) {
        self.names = names;
    }

    pub(crate) fn declares(&self, name: &str) -> bool {
        !self.names.is_empty() && self.names.contains(name)
    }

    /// Use the ordinary environment resolver, with its one lookup rule. The
    /// views are never captured by compiled macros or relinked links; those
    /// name the real, live environments' records.
    ///
    /// Through a shared context: the view is a frame, whose binds and
    /// imports take no borrow and allocate nothing (#834).
    pub fn view(&mut self, env: &Rc<Environment>, cx: &Cx<'_>) -> Rc<Environment> {
        if self.bindings.is_empty() {
            return env.clone();
        }
        if let Some(view) = self.views.get(&env.env_id()) {
            return view.clone();
        }
        let mut declarations = Vec::new();
        let mut ancestor = Some(env);
        while let Some(current) = ancestor {
            declarations.extend(
                self.bindings
                    .iter()
                    .filter(|d| d.env.env_id() == current.env_id()),
            );
            ancestor = current.parent();
        }
        let view = if declarations.is_empty() {
            env.clone()
        } else {
            #[expect(
                clippy::disallowed_methods,
                reason = "[cx] a lookup-only view over `env`: it binds `UNSPECIFIED` and the \
                          form's declaration cells, values of the form's context, beneath which \
                          nothing collects; it lives for one form's expansion"
            )]
            let view = Rc::new(Environment::child_frame(env.clone()));
            for declaration in declarations.into_iter().rev() {
                if let Some(cell) = declaration.cell {
                    // Every view must name the same declaration location, or
                    // a local macro would mistake its own global for a foreign
                    // binding and relink it to the value preceding the define.
                    // Each imports the one cell, so each answers its `Cell`.
                    cx.import_cell_in_frame(
                        NamespaceView::of(&view),
                        declaration.name.clone(),
                        cell,
                    );
                } else {
                    cx.define_with_scopes_in_frame(
                        NamespaceView::of(&view),
                        declaration.name.clone(),
                        declaration.scopes.clone(),
                        Value::UNSPECIFIED,
                    );
                }
            }
            view
        };
        self.views.insert(env.env_id(), view.clone());
        view
    }
}

impl Desugarer<'_> {
    pub(super) fn expansion_env(&self, env: &Rc<Environment>, cx: &Cx<'_>) -> Rc<Environment> {
        self.declarations.borrow_mut().view(env, cx)
    }

    pub(super) fn declare_top_level_variable(
        &self,
        name: &Rc<str>,
        scopes: &ScopeSet,
        cx: &mut Cx<'_>,
    ) {
        if self.top_level.get() {
            let env = self
                .splicing
                .as_ref()
                .map_or(&self.env, |context| &context.env);
            self.declarations
                .borrow_mut()
                .declare(env.clone(), name.clone(), scopes.clone(), cx);
        }
    }

    /// Expand `form`, a use of the macro object `mac`, whose body is
    /// `compiled`.
    ///
    /// Both sites of its literal comparisons are given the form's relinked
    /// names (#837): a literal of a generated macro and an input of this
    /// use may each be an identifier relinking renamed, whose meaning is
    /// the form's table's and no environment's. `put_back_carried` has
    /// put the macro's own back before this is called. With a `stamp`, the
    /// expansion's identifiers are stamped with the use's location as the
    /// output flip copies them (#794).
    pub(super) fn expand_macro<'gc>(
        &self,
        mac: Value<'gc>,
        compiled: &patina_core::CompiledMacro,
        form: Value<'gc>,
        cx: &mut FormCx<'_, 'gc>,
        stamp: Option<&patina_core::ExpansionStamp<'_>>,
    ) -> std::result::Result<patina_macros::MacroExpansion<'gc>, patina_macros::MacroError> {
        let use_env = self.expansion_env(&self.env, cx);
        let definition_env = compiled
            .definition_env
            .as_ref()
            .map(|env| self.expansion_env(env, cx));
        let depth = self.open_forms.borrow().depth();
        let names = self.form_relinks(cx);
        let use_site = self.site(&use_env, &names);
        patina_macros::macro_expander::expand_macro_at_sites(
            mac,
            form,
            cx,
            definition_env.as_ref().map(|env| patina_macros::Site {
                env,
                scopes: &compiled.definition_scopes,
                relinked: use_site.relinked,
            }),
            Some(use_site),
            depth,
            stamp,
        )
    }

    /// What this form relinked, for [`Self::site`].
    pub(super) fn form_relinks<'a>(&'a self, cx: &FormCx<'a, '_>) -> FormRelinks<'a> {
        FormRelinks {
            early: &self.early,
            literals: cx.literals,
        }
    }

    /// The place this desugarer is at, as the literal matcher asks for it.
    /// `env` is its expansion environment.
    pub(super) fn site<'a>(
        &'a self,
        env: &'a Rc<Environment>,
        names: &'a FormRelinks<'a>,
    ) -> patina_macros::Site<'a> {
        patina_macros::Site {
            env,
            scopes: &self.current_scopes,
            relinked: self.early.any_named_elsewhere().then_some(names as _),
        }
    }
}

/// What the literal matcher asks of a form about its identifiers: the form's
/// table of relinked names (#837) with the pool its links are entries of, and
/// its foreign expansions (#1621).
pub(super) struct FormRelinks<'a> {
    early: &'a EarlyBinding,
    literals: &'a LiteralPool,
}

impl patina_macros::RelinkedNames for FormRelinks<'_> {
    fn binding<'gc>(
        &self,
        name: &str,
        scopes: &ScopeSet,
        cx: &Cx<'gc>,
    ) -> Option<(patina_core::BindingLocation, Option<Value<'gc>>)> {
        if scopes.is_empty() {
            return None;
        }
        let (_, link) = self.early.relinked(name, scopes)?;
        // The pool is the form's, so the link is one of its entries, and
        // its record is live beneath the form's context. The location is
        // read now and held across nothing.
        let linkable = cx.linkable(self.literals, link);
        Some((cx.linked_location(linkable), cx.linked_value(linkable)))
    }

    fn written_in(&self, scopes: &ScopeSet) -> Option<Rc<Environment>> {
        self.early.written_in(scopes)
    }
}
