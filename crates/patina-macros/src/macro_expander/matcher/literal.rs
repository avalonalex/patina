//! Literal matching: when an input matches a literal in a `syntax-rules`
//! pattern.
//!
//! R7RS §4.3.2 gives two ways for an input identifier to match a literal: the
//! two occurrences have the same lexical binding, or they are the same
//! identifier and neither has one. Both are answered here by *resolving* the
//! two — the literal where the macro was defined, the input where it is used —
//! against the scoped bindings the desugarer records for every binding form it
//! enters (`enter_binding_form`).

use crate::macro_expander::Site;
use patina_core::{Cx, NamespaceView, RelinkTarget, Value};
use patina_runtime::{Environment, ScopeId, ScopeSet};
use std::rc::Rc;

/// Does `input` match the pattern literal `lit`?
///
/// Identifiers match when both reach the same local binding, or neither
/// reaches one and both name one global binding, however each is spelled
/// ([`denotes_same_binding`]), or neither is bound at all and they are spelled
/// alike ([`is_one_name`]).
/// A literal that is not an identifier is a datum and compares as one.
///
/// An identifier relinking renamed (#837) is neither kind of global: the
/// spelling it was given is bound nowhere, and what it means is the record
/// its site's [`RelinkedNames`] answers. Local bindings still come first, a
/// template's own binder of the spelling among them. Then, with neither
/// local:
///
/// | Literal | Input | Match when |
/// |---|---|---|
/// | not relinked | not relinked | the rules above, untouched |
/// | relinked | relinked | the two records' cells are one location, or hold one keyword |
/// | one relinked, one spelling | | the other's by-name location in its site is the record's |
/// | one relinked, two spellings | | the same, or both hold one keyword |
///
/// So a program's own binding of the spelling, or no binding at all, never
/// matches a relinked identifier by being spelled like it, and two
/// identifiers relinked to one binding match however each is spelled.
///
/// One binding that scopes select can be what an identifier was relinked to: a
/// top-level definition that a library's macro introduced. The library's own
/// literal reaches it by its scopes, and a name from another place by its
/// record. The two are spelled otherwise, and match by the definition
/// ([`is_introduced`]). The literal can have a record as well, where its
/// template defines a name that the template's library has too. Its scopes
/// come first there as they do for a reference.
///
/// [`RelinkedNames`]: crate::macro_expander::RelinkedNames
///
/// This used to be a spelling test with a veto: the desugarer kept the set of
/// names bound anywhere around the use site, and an input whose spelling was
/// in it could not match. A set of spellings cannot say *which* binding, and
/// the rules added to decide whose identifiers the veto could reach moved the
/// error between shapes rather than removing it. A template that binds `token`
/// and passes it to a helper whose literal is an outer `token` took the
/// literal arm; the same template passing the user's own `token` — the outer
/// one, and so the literal's binding — was refused. Triage family 41; chibi and
/// Gauche answer both by binding, and so does this.
pub fn matches_literal<'gc>(
    lit: Value<'gc>,
    input: Value<'gc>,
    cx: &Cx<'gc>,
    definition: Option<Site<'_>>,
    use_site: Option<Site<'_>>,
    macro_scope: Option<ScopeId>,
) -> bool {
    let Some(lit_name) = cx.get_symbol_or_identifier_name(lit) else {
        return cx.tagged_values_equal(lit, input);
    };
    let Some(input_name) = cx.get_symbol_or_identifier_name(input) else {
        return false;
    };
    let (lit_name, input_name) = (lit_name, input_name);
    // The expansion flipped its own scope onto the input, so an input
    // identifier carrying nothing else was written at the use site. The scope
    // can stay in the set it is resolved with: it was made after every binding
    // that exists, and a binding is asked only for what is older than its own
    // newest scope (`ScopeSet::binds`).
    //
    // Each question below reads bindings through `cx`, whose namespace steps
    // borrow the heap shared, beside the two names' borrows above: a read
    // here may not become a write.
    let lit_binding = || local_binding(lit_name, scopes_of(lit, cx), None, definition, cx);
    let input_binding =
        || local_binding(input_name, scopes_of(input, cx), macro_scope, use_site, cx);
    // What relinking gave each side, asked with the identifier's own
    // scopes. Nothing is computed for a site with no relinked names, which
    // is every site of a form that relinked nothing. It is what the
    // identifier means only where its scopes select no binding.
    let lit_relinked = || relinked_binding(lit, lit_name, definition, cx);
    let input_relinked = || relinked_binding(input, input_name, use_site, cx);
    // Where each side is looked up as a global: in the library whose macro
    // wrote it, and otherwise at its site.
    let (lit_home, input_home) = (
        written_in(lit, definition, cx),
        written_in(input, use_site, cx),
    );
    let lit_global = at_home(definition, lit_home.as_ref());
    let input_global = at_home(use_site, input_home.as_ref());

    if lit_name == input_name {
        let (lit_local, input_local) = (lit_binding(), input_binding());
        if lit_local.is_some() || input_local.is_some() {
            return lit_local == input_local;
        }
        return match (lit_relinked(), input_relinked()) {
            (None, None) => is_one_name(lit_name, lit_global, input_global, cx),
            (Some(lit), Some(input)) => one_relinked_binding(&lit, &input, cx),
            (Some(lit), None) => is_named_by(&lit, input_name, input_global, false, cx),
            (None, Some(input)) => is_named_by(&input, lit_name, lit_global, false, cx),
        };
    }
    // Spelled differently, the two can still be one binding — a global
    // imported under a rename, or one binding two expansions relinked.
    // A binding that scopes select is another one, unless the other side was
    // relinked to it.
    let lit_relinked = lit_relinked().filter(|_| lit_binding().is_none());
    let input_relinked = input_relinked().filter(|_| input_binding().is_none());
    match (lit_relinked, input_relinked) {
        (None, None) => {
            denotes_same_binding(lit_name, input_name, lit_global, input_global, cx)
                && lit_binding().is_none()
                && input_binding().is_none()
        }
        (Some(lit), Some(input)) => one_relinked_binding(&lit, &input, cx),
        (Some(lit), None) => match input_binding() {
            None => is_named_by(&lit, input_name, input_global, true, cx),
            Some(scopes) => is_introduced(&lit, input_name, &scopes, use_site, cx),
        },
        (None, Some(input)) => match lit_binding() {
            None => is_named_by(&input, lit_name, lit_global, true, cx),
            Some(scopes) => is_introduced(&input, lit_name, &scopes, definition, cx),
        },
    }
}

/// What a relinked identifier means: where its record's cell is, and what
/// the cell holds.
type RelinkedBinding<'gc> = (patina_core::BindingLocation, Option<Value<'gc>>);

/// The binding relinking gave the identifier `tv`, spelled `name`, if its
/// site's table answers it (#837).
fn relinked_binding<'gc>(
    tv: Value<'gc>,
    name: &str,
    site: Option<Site<'_>>,
    cx: &Cx<'gc>,
) -> Option<RelinkedBinding<'gc>> {
    let names = site?.relinked?;
    names.binding(name, &scopes_of(tv, cx), cx)
}

/// Whether two relinked identifiers mean one binding: their records' cells
/// are one location, or hold one keyword, as [`denotes_same_binding`]
/// compares two names (a frame keyword relinked twice is two snapshot
/// records over two cells, holding one macro).
fn one_relinked_binding<'gc>(
    lit: &RelinkedBinding<'gc>,
    input: &RelinkedBinding<'gc>,
    cx: &Cx<'gc>,
) -> bool {
    lit.0 == input.0 || one_keyword(lit.1, input.1, cx)
}

/// The library whose macro wrote the identifier `tv`, if it is another than
/// `site`'s ([`RelinkedNames::written_in`]).
///
/// Two libraries that do not bind `by` mean one by it, whatever the program
/// that uses their macros has under the name (#1621).
///
/// [`RelinkedNames::written_in`]: crate::macro_expander::RelinkedNames::written_in
fn written_in<'gc>(
    tv: Value<'gc>,
    site: Option<Site<'_>>,
    cx: &Cx<'gc>,
) -> Option<Rc<Environment>> {
    let names = site?.relinked?;
    names.written_in(&scopes_of(tv, cx))
}

/// `site`, or its like in `home`, if there is one.
fn at_home<'a>(site: Option<Site<'a>>, home: Option<&'a Rc<Environment>>) -> Option<Site<'a>> {
    let site = site?;
    let env = home.unwrap_or(site.env);
    Some(Site { env, ..site })
}

/// Whether an identifier spelled otherwise than one that was relinked is the
/// binding `relinked` means, where its own scopes select the binding at
/// `scopes` in `site`.
///
/// The library's own mention of a definition that one of its macros
/// introduced, as in a literal of a macro that the same expansion defines,
/// reaches the definition by its scopes. A mention of it that comes out of an
/// expansion somewhere else is relinked to it. So the two are compared by
/// where the definition is.
fn is_introduced<'gc>(
    relinked: &RelinkedBinding<'gc>,
    name: &str,
    scopes: &ScopeSet,
    site: Option<Site<'_>>,
    cx: &Cx<'gc>,
) -> bool {
    site.and_then(|site| introduced_binding(name, scopes, site, cx))
        .is_some_and(|introduced| one_relinked_binding(relinked, &introduced, cx))
}

/// The top-level definition of `name` at `scopes` that a macro introduced in
/// `site`'s program or library, as a mention of it is relinked to it; `None`
/// for a local binding.
fn introduced_binding<'gc>(
    name: &str,
    scopes: &ScopeSet,
    site: Site<'_>,
    cx: &Cx<'gc>,
) -> Option<RelinkedBinding<'gc>> {
    let found = cx.introduced_definition(NamespaceView::of(site.env), name, scopes)?;
    let root = site.env.root();
    let target = RelinkTarget::Introduced(&found);
    let link = cx.relink_link(NamespaceView::of(&root), name, target)?;
    Some((cx.linked_location(link), cx.linked_value(link)))
}

/// Whether the name `name`, resolved by name in `site`, is the binding
/// `relinked` means: its location is the record's cell's. Where the two
/// are spelled differently (`by_keyword`), also where both hold one
/// keyword, [`denotes_same_binding`]'s rule. A name that is unbound, or has
/// no site to be looked up in, is not it.
fn is_named_by<'gc>(
    relinked: &RelinkedBinding<'gc>,
    name: &str,
    site: Option<Site<'_>>,
    by_keyword: bool,
    cx: &Cx<'gc>,
) -> bool {
    let Some(site) = site else {
        return false;
    };
    cx.binding_location(NamespaceView::of(site.env), name)
        .is_some_and(|location| location == relinked.0)
        || (by_keyword && one_keyword(relinked.1, cx.lookup(site.env, name), cx))
}

/// Whether both values are one keyword.
fn one_keyword<'gc>(a: Option<Value<'gc>>, b: Option<Value<'gc>>, cx: &Cx<'gc>) -> bool {
    a == b && a.is_some_and(|value| is_keyword(value, cx))
}

/// Whether `value` is a syntactic keyword's: a core-syntax marker or a macro
/// object. The marker is asked for first, since asking for a macro clones
/// its body's `Rc` out of the heap.
fn is_keyword<'gc>(value: Value<'gc>, cx: &Cx<'gc>) -> bool {
    cx.get_core_syntax(value).is_some() || cx.get_macro(value).is_some()
}

/// The local binding `name` reaches from `site`, named by its scope set; `None`
/// for a global or an unbound name.
///
/// `own` is what the identifier carries. Carrying nothing but `ignoring` means
/// it was written at the site, and so stands in the site's scopes.
fn local_binding(
    name: &str,
    own: ScopeSet,
    ignoring: Option<ScopeId>,
    site: Option<Site<'_>>,
    cx: &Cx<'_>,
) -> Option<ScopeSet> {
    let site = site?;
    let scopes = if own.iter().all(|scope| Some(*scope) == ignoring) {
        site.scopes
    } else {
        &own
    };
    cx.scoped_binding_of(NamespaceView::of(site.env), name, scopes)
}

/// Whether `name`, which reaches no local binding on either side, means the
/// same on both: one global binding ([`denotes_same_binding`]), or none.
///
/// Neither side reaching a local binding used to settle a pair spelled alike
/// as a match, whatever the two globals were. So once a program defined over
/// an imported `else`, `(cond (#f 0) (else 1))` still took the else clause —
/// the program's variable and `(scheme base)`'s keyword read as one binding
/// because neither is local. chibi and Gauche evaluate the variable (#450).
/// The same shape for a template's *reference* was #407: an import is the
/// exporting library's location (#406), so where the two names lead is a
/// question [`Environment::binding_location`] answers exactly.
///
/// A name bound on one side alone is two names: a library's literal `by` that
/// the library does not bind is not the program's variable `by`, and a library
/// that does not import `else` has none for `cond` (#1621, the owner's
/// decision 4 in `PRD/macro/SYNTAX_CASE_DESIGN.md`; chibi and Chez agree).
/// Nor do two variables match because they hold one value, so the answer does
/// not change with an assignment (#1621).
///
/// A name with no site to look it up in matches by its spelling.
///
/// [`Environment::binding_location`]: patina_runtime::Environment::binding_location
fn is_one_name(
    name: &str,
    definition: Option<Site<'_>>,
    use_site: Option<Site<'_>>,
    cx: &Cx<'_>,
) -> bool {
    let (Some(lit), Some(input)) = (definition, use_site) else {
        return true;
    };
    let is_bound = |site: Site<'_>| {
        cx.binding_location(NamespaceView::of(site.env), name)
            .is_some()
    };
    match (is_bound(lit), is_bound(input)) {
        (false, false) => true,
        (true, true) => denotes_same_binding(name, name, definition, use_site, cx),
        _ => false,
    }
}

fn scopes_of<'gc>(tv: Value<'gc>, cx: &Cx<'gc>) -> ScopeSet {
    cx.get_identifier_data_any(tv)
        .map(|(_, scopes)| scopes)
        .unwrap_or_default()
}

/// R7RS §4.3.2's same-binding half for two global names, however each is
/// spelled: a global imported under a rename still matches its own literal.
///
/// ```scheme
/// (import (scheme base) (rename (scheme base) (else alt)))
/// (cond (#f 1) (alt 42))     ;; chibi => 42
/// ```
///
/// Each name is resolved in its own environment — the literal's in the one the
/// macro was defined in, the input's at the use site — which is what the report
/// specifies. [`matches_literal`] takes a yes only where neither reaches a
/// local binding.
///
/// A variable is its location: an import is the exporter's cell, whatever
/// name it is given (#834), while a second binding that holds the same
/// procedure or number is another one, as `(define head car)` makes (#1285).
/// A keyword is its object, a core-syntax marker or a macro, whichever cells
/// hold it, as where a host defines `else`'s value as `otherwise`
/// (`a_hosts_second_name_is_the_same_keyword_but_another_variable`).
fn denotes_same_binding(
    lit_name: &str,
    input_name: &str,
    definition: Option<Site<'_>>,
    use_site: Option<Site<'_>>,
    cx: &Cx<'_>,
) -> bool {
    let (Some(definition), Some(use_site)) = (definition, use_site) else {
        return false;
    };
    let Some(value) = cx.lookup(definition.env, lit_name) else {
        return false;
    };
    // Two names that hold two values are not one location. Nor are they one
    // keyword, and the test for a keyword below relies on that: it looks at
    // the literal's value alone. Most calls end here: a `cond` clause's test
    // against `else` and `=>`.
    if cx.lookup(use_site.env, input_name) != Some(value) {
        return false;
    }
    is_keyword(value, cx)
        || cx.binding_location(NamespaceView::of(definition.env), lit_name)
            == cx.binding_location(NamespaceView::of(use_site.env), input_name)
}

/// The matcher's rule for an identifier relinking renamed (#837), one case
/// for each row of [`matches_literal`]'s table, over a hand-made table of
/// relinked names: what the desugarer's form table answers is here an
/// identifier's spelling and scopes mapped to a binding of the `library`
/// environment.
#[cfg(test)]
mod relinked_tests {
    use super::*;
    use crate::macro_expander::{RelinkedNames, test_macro_object};
    use patina_core::{BindingLocation, CoreForm, NoGcScope, TaggedValue};

    /// Each relinked identifier, by spelling and scope, with the name its
    /// binding has in `library`.
    struct Table {
        library: Rc<Environment>,
        entries: Vec<(&'static str, usize, &'static str)>,
    }

    impl RelinkedNames for Table {
        fn binding<'gc>(
            &self,
            name: &str,
            scopes: &ScopeSet,
            cx: &Cx<'gc>,
        ) -> Option<(BindingLocation, Option<Value<'gc>>)> {
            let (_, _, bound) = self
                .entries
                .iter()
                .find(|(spelling, scope, _)| *spelling == name && *scopes == one(*scope))?;
            let location = cx.binding_location(NamespaceView::of(&self.library), bound)?;
            Some((location, cx.lookup(&self.library, bound)))
        }

        fn written_in(&self, _: &ScopeSet) -> Option<Rc<Environment>> {
            None
        }
    }

    fn one(scope: usize) -> ScopeSet {
        ScopeSet::singleton(ScopeId(scope))
    }

    /// The environments of every case. `library` binds four pairs of names,
    /// each pair to one value in two cells: `lit` and `twin` to a
    /// bytevector, an object that is no keyword, `count` and `zero` to the
    /// fixnum 0, `else` and `alt` to a core-syntax marker, and `mac` and
    /// `mac-2` to a macro; and `other` to another bytevector. `importer`
    /// imports `lit` and `else` under the spellings `lit.7` and `else.7`,
    /// and `lit` and `count` under `renamed` and `tally`; `program` binds a
    /// `lit.7`, an `else.7` and a `lit` of its own; `empty` binds nothing.
    struct World {
        heap: patina_core::SharedHeap,
        library: Rc<Environment>,
        importer: Rc<Environment>,
        program: Rc<Environment>,
        empty: Rc<Environment>,
    }

    fn world() -> World {
        let heap = patina_core::new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        let object = |n: u8| heap.borrow().alloc_bytevector(vec![n]);
        let shared = object(1);
        library.define(&heap, "lit", shared);
        library.define(&heap, "twin", shared);
        library.define(&heap, "other", object(2));
        library.define(&heap, "count", TaggedValue::fixnum(0));
        library.define(&heap, "zero", TaggedValue::fixnum(0));
        let marker = heap.borrow().core_syntax(CoreForm::Else);
        library.define(&heap, "else", marker);
        library.define(&heap, "alt", marker);
        let mac = NoGcScope::with_cx(&heap, |cx| test_macro_object(cx, vec![]).tagged());
        library.define(&heap, "mac", mac);
        library.define(&heap, "mac-2", mac);
        let importer = Rc::new(Environment::with_heap(&heap));
        for (import, name) in [
            ("lit.7", "lit"),
            ("else.7", "else"),
            ("renamed", "lit"),
            ("tally", "count"),
        ] {
            let cell = library.cell_of(&heap, name).expect("the library's cell");
            importer.import_cell(&heap, import, cell);
        }
        let program = Rc::new(Environment::with_heap(&heap));
        program.define(&heap, "lit.7", object(3));
        program.define(&heap, "else.7", object(3));
        program.define(&heap, "lit", object(4));
        let empty = Rc::new(Environment::with_heap(&heap));
        World {
            heap,
            library,
            importer,
            program,
            empty,
        }
    }

    /// An identifier: `(spelling, Some(scope))`, or a plain symbol.
    type Ident = (&'static str, Option<usize>);

    /// Whether the literal `lit`, of a macro defined in `definition`,
    /// matches the input `input`, used in `use_site`, with `table`'s
    /// relinked names on both sites.
    fn matches(
        world: &World,
        table: &Table,
        (lit, definition): (Ident, &Rc<Environment>),
        (input, use_site): (Ident, &Rc<Environment>),
    ) -> bool {
        patina_core::NoGcScope::with_cx(&world.heap, |cx| {
            let make = |(name, scope): Ident| match scope {
                Some(scope) => cx.alloc_identifier(Rc::from(name), one(scope)),
                None => cx.intern_symbol(name),
            };
            let (lit, input) = (make(lit), make(input));
            let no_scopes = ScopeSet::new();
            let site = |env| {
                Some(Site {
                    env,
                    scopes: &no_scopes,
                    relinked: Some(table as &dyn RelinkedNames),
                })
            };
            matches_literal(lit, input, cx, site(definition), site(use_site), None)
        })
    }

    fn table(world: &World) -> Table {
        Table {
            library: Rc::clone(&world.library),
            entries: vec![
                ("lit.7", 7, "lit"),
                ("lit.7", 9, "other"),
                ("lit.9", 9, "lit"),
                ("twin.7", 7, "twin"),
                ("other.7", 7, "other"),
                ("count.7", 7, "count"),
                ("count.9", 9, "count"),
                ("zero.7", 7, "zero"),
                ("else.7", 7, "else"),
                ("else.7", 9, "alt"),
                ("alt.7", 7, "alt"),
                ("mac.7", 7, "mac"),
                ("mac-2.7", 7, "mac-2"),
            ],
        }
    }

    /// Two relinked identifiers match where their records' cells are one
    /// location, however each is spelled and whatever the cell holds, or
    /// where two cells hold one keyword; and not otherwise, two cells that
    /// hold one object or both hold `0` included.
    #[test]
    fn two_relinked_identifiers_match_by_location_or_one_keyword() {
        let world = world();
        let table = table(&world);
        let case = |lit: Ident, input: Ident| {
            matches(&world, &table, (lit, &world.empty), (input, &world.empty))
        };
        assert!(
            case(("lit.7", Some(7)), ("lit.7", Some(7))),
            "one identifier"
        );
        assert!(
            case(("lit.7", Some(7)), ("lit.9", Some(9))),
            "one location under two spellings"
        );
        assert!(
            case(("count.7", Some(7)), ("count.9", Some(9))),
            "one location, which holds no heap object"
        );
        assert!(
            case(("else.7", Some(7)), ("alt.7", Some(7))),
            "two cells that hold one core-syntax marker"
        );
        assert!(
            case(("else.7", Some(7)), ("else.7", Some(9))),
            "two cells that hold one core-syntax marker, under one spelling"
        );
        assert!(
            case(("mac.7", Some(7)), ("mac-2.7", Some(7))),
            "two cells that hold one macro"
        );
        assert!(
            !case(("else.7", Some(7)), ("mac.7", Some(7))),
            "two cells, two keywords"
        );
        assert!(
            !case(("lit.7", Some(7)), ("twin.7", Some(7))),
            "two cells that hold one object, which is no keyword"
        );
        assert!(
            !case(("lit.7", Some(7)), ("other.7", Some(7))),
            "two cells, two objects"
        );
        assert!(
            !case(("lit.7", Some(7)), ("lit.7", Some(9))),
            "two cells, two objects, under one spelling"
        );
        assert!(
            !case(("count.7", Some(7)), ("zero.7", Some(7))),
            "two cells that both hold 0 are two bindings"
        );
    }

    /// One relinked identifier and a name spelled like it: a match only
    /// where the name, in its own site, is the record's location. A
    /// program's own binding of the spelling and an unbound name are not
    /// it, on either side, nor is a binding of the spelling that holds the
    /// very keyword the record's cell holds: holding one keyword is the
    /// rule for two spellings only (#837's mutation stage).
    #[test]
    fn a_relinked_identifier_and_a_name_of_its_spelling_match_by_location() {
        let world = world();
        let table = table(&world);
        let copies = Rc::new(Environment::with_heap(&world.heap));
        for (spelling, bound) in [("lit.7", "lit"), ("else.7", "else")] {
            let relinked: Ident = (spelling, Some(7));
            let name: Ident = (spelling, None);
            let held = world.library.get(&world.heap, bound);
            copies.define(&world.heap, spelling, held.expect("the library's value"));
            for (site, expected, what) in [
                (&world.importer, true, "the name is the record's location"),
                (
                    &world.program,
                    false,
                    "the program's own binding of the spelling",
                ),
                (
                    &copies,
                    false,
                    "another binding of the spelling, which holds what the record's cell does",
                ),
                (&world.empty, false, "an unbound name"),
            ] {
                assert_eq!(
                    matches(&world, &table, (relinked, &world.empty), (name, site)),
                    expected,
                    "`{spelling}`, a relinked literal, and an input where {what}"
                );
                assert_eq!(
                    matches(&world, &table, (name, site), (relinked, &world.empty)),
                    expected,
                    "`{spelling}`, a relinked input, and a literal where {what}"
                );
            }
        }
    }

    /// One relinked identifier and a name spelled otherwise: a match where
    /// the name is the record's location, or where both hold one keyword;
    /// not where it is another binding, one of the same object or number
    /// included, or unbound.
    #[test]
    fn a_relinked_identifier_and_a_name_spelled_otherwise_match_by_location_or_one_keyword() {
        let world = world();
        let table = table(&world);
        for (relinked, name, site, expected, what) in [
            (
                "lit.7",
                "lit",
                &world.library,
                true,
                "the binding itself, by its own name",
            ),
            (
                "lit.7",
                "renamed",
                &world.importer,
                true,
                "an import of it under a rename",
            ),
            (
                "count.7",
                "tally",
                &world.importer,
                true,
                "an import under a rename of a binding that holds a number",
            ),
            (
                "else.7",
                "alt",
                &world.library,
                true,
                "another cell that holds the same core-syntax marker",
            ),
            (
                "mac.7",
                "mac-2",
                &world.library,
                true,
                "another cell that holds the same macro",
            ),
            (
                "lit.7",
                "twin",
                &world.library,
                false,
                "another cell that holds the same object, which is no keyword",
            ),
            (
                "count.7",
                "zero",
                &world.library,
                false,
                "another cell that holds the same number",
            ),
            ("lit.7", "other", &world.library, false, "another binding"),
            (
                "lit.7",
                "lit",
                &world.program,
                false,
                "the program's own binding",
            ),
            ("lit.7", "lit", &world.empty, false, "an unbound name"),
        ] {
            let (relinked, name): (Ident, Ident) = ((relinked, Some(7)), (name, None));
            assert_eq!(
                matches(&world, &table, (relinked, &world.empty), (name, site)),
                expected,
                "a relinked literal, and an input that is {what}"
            );
            assert_eq!(
                matches(&world, &table, (name, site), (relinked, &world.empty)),
                expected,
                "a relinked input, and a literal that is {what}"
            );
        }
    }

    /// A definition that a macro introduced is mentioned by its scopes in the
    /// library that holds it, and by a relinked identifier elsewhere: the two
    /// match by the definition's location, or where two hold one keyword
    /// (#1448). A binding of a frame, which nothing is relinked to, is none.
    #[test]
    fn a_relinked_identifier_and_a_mention_by_scopes_match_by_the_definition() {
        /// Each relinked identifier, by spelling, with the definition it was
        /// relinked to.
        struct Introduced<'a>(
            &'a Rc<Environment>,
            &'a [(&'static str, &'static str, usize)],
        );
        impl RelinkedNames for Introduced<'_> {
            fn binding<'gc>(
                &self,
                name: &str,
                _: &ScopeSet,
                cx: &Cx<'gc>,
            ) -> Option<(BindingLocation, Option<Value<'gc>>)> {
                let (_, bound, scope) = self.1.iter().find(|(spelling, ..)| *spelling == name)?;
                let library = NamespaceView::of(self.0);
                let found = cx.introduced_definition(library, bound, &one(*scope))?;
                let link = cx.relink_link(library, bound, RelinkTarget::Introduced(&found))?;
                Some((cx.linked_location(link), cx.linked_value(link)))
            }

            fn written_in(&self, _: &ScopeSet) -> Option<Rc<Environment>> {
                None
            }
        }

        let heap = patina_core::new_shared_heap();
        let library = Rc::new(Environment::with_heap(&heap));
        let mac = || NoGcScope::with_cx(&heap, |cx| test_macro_object(cx, vec![]).tagged());
        let (shared, zero) = (mac(), TaggedValue::fixnum(0));
        for (name, scope, value) in [
            ("helper", 3, shared),
            ("helper", 4, mac()),
            ("alias", 5, shared),
            ("count", 3, zero),
            ("count", 4, zero),
            ("both", 8, mac()),
        ] {
            library.define_with_scopes(&heap, name, one(scope), value);
        }
        library.define_introduced_global("state".into(), one(3), "state #3".into());
        library.define(&heap, "state #3", zero);
        #[expect(
            clippy::disallowed_methods,
            reason = "[test] a test's frame, binding only a macro that its library holds; the \
                      test evaluates nothing"
        )]
        let frame = Rc::new(Environment::child_frame(Rc::clone(&library)));
        frame.define_with_scopes(&heap, "helper", one(6), shared);

        let names = [
            ("k.1", "helper", 3),
            ("c.1", "count", 3),
            ("s.1", "state", 3),
            ("b.1", "both", 8),
            ("both", "count", 3),
        ];
        let names = Introduced(&library, &names);
        // Whether two identifiers match, each spelled and with one scope: the
        // first as the literal and the second as the input, and then the
        // other way round.
        let match_each_way = |pair: [(&str, usize); 2]| {
            NoGcScope::with_cx(&heap, |cx| {
                let [a, b] = pair.map(|(name, scope)| {
                    let (name, scopes) = (Rc::from(name), one(scope));
                    cx.alloc_identifier(name, scopes)
                });
                let site = Some(Site {
                    env: &frame,
                    scopes: &ScopeSet::new(),
                    relinked: Some(&names as &dyn RelinkedNames),
                });
                let matches = |lit, input| matches_literal(lit, input, cx, site, site, None);
                [matches(a, b), matches(b, a)]
            })
        };
        for (relinked, name, scope, expected, what) in [
            ("k.1", "helper", 3, true, "the keyword"),
            (
                "k.1",
                "helper",
                4,
                false,
                "another use's keyword of the name",
            ),
            ("k.1", "alias", 5, true, "another binding of the same macro"),
            ("k.1", "helper", 6, false, "a frame's binding"),
            ("k.1", "helper", 9, false, "a name that no scope binds"),
            ("k.1", "count", 3, false, "a variable"),
            ("c.1", "count", 3, true, "the variable"),
            (
                "c.1",
                "count",
                4,
                false,
                "another that holds the same number",
            ),
            (
                "b.1",
                "both",
                8,
                true,
                "a name that was relinked, and that its scopes select since",
            ),
            (
                "c.1",
                "both",
                8,
                false,
                "the same, for what it was relinked to",
            ),
            ("c.1", "both", 9, true, "that name where no scope binds it"),
            ("s.1", "state", 3, true, "the variable, a renamed global"),
            (
                "s.1",
                "count",
                3,
                false,
                "one that is not, and holds the same",
            ),
        ] {
            let matched = match_each_way([(relinked, 7), (name, scope)]);
            assert_eq!(matched, [expected; 2], "{what}");
        }
        let matched = match_each_way([("both", 8), ("count", 3)]);
        assert_eq!(
            matched, [false; 2],
            "a name by its scopes, for the variable it was relinked to"
        );
    }

    /// Two names spelled differently, neither relinked: the same rule, each
    /// name in its own site.
    #[test]
    fn two_names_spelled_otherwise_match_by_location_or_one_keyword() {
        let world = world();
        let table = table(&world);
        for (one, other, site, expected, what) in [
            (
                "lit",
                "renamed",
                &world.importer,
                true,
                "an import under a rename",
            ),
            (
                "count",
                "tally",
                &world.importer,
                true,
                "an import under a rename of a binding that holds a number",
            ),
            (
                "else",
                "alt",
                &world.library,
                true,
                "two cells that hold one core-syntax marker",
            ),
            (
                "mac",
                "mac-2",
                &world.library,
                true,
                "two cells that hold one macro",
            ),
            (
                "else",
                "mac",
                &world.library,
                false,
                "two cells, two keywords",
            ),
            (
                "else",
                "lit",
                &world.library,
                false,
                "a keyword and a variable",
            ),
            (
                "lit",
                "twin",
                &world.library,
                false,
                "two cells that hold one object, which is no keyword",
            ),
            (
                "count",
                "zero",
                &world.library,
                false,
                "two cells that both hold 0",
            ),
            ("lit", "nowhere", &world.empty, false, "an unbound name"),
            (
                "nowhere",
                "nothing",
                &world.empty,
                false,
                "two unbound names",
            ),
        ] {
            let one = ((one, None), &world.library);
            let other = ((other, None), site);
            assert_eq!(matches(&world, &table, one, other), expected, "{what}");
            assert_eq!(
                matches(&world, &table, other, one),
                expected,
                "{what}, the literal and the input exchanged"
            );
        }
    }

    /// Local bindings come first: where a binding's scopes select a
    /// relinked identifier on its side, a template's own binder of the
    /// spelling, the table is not asked, and the comparison is of the two
    /// local bindings.
    #[test]
    fn a_local_binding_of_a_relinked_spelling_is_compared_first() {
        let world = world();
        let table = table(&world);
        let local = Rc::new(Environment::with_heap(&world.heap));
        local.define_with_scopes(&world.heap, "lit.7", one(7), TaggedValue::UNSPECIFIED);
        let relinked: Ident = ("lit.7", Some(7));
        assert!(
            matches(&world, &table, (relinked, &local), (relinked, &local)),
            "both sides reach the one local binding"
        );
        assert!(
            !matches(&world, &table, (relinked, &local), (relinked, &world.empty)),
            "a local binding on one side only, though the table answers both alike"
        );
        assert!(
            !matches(
                &world,
                &table,
                (relinked, &local),
                (("lit.9", Some(9)), &world.empty)
            ),
            "and under two spellings"
        );
    }

    /// With no relinked names on either site, and for identifiers the
    /// table does not answer, the comparison is what it was.
    #[test]
    fn identifiers_the_table_does_not_answer_compare_as_before() {
        let world = world();
        let table = table(&world);
        let plain: Ident = ("lit", None);
        assert!(
            matches(
                &world,
                &table,
                (plain, &world.library),
                (plain, &world.library)
            ),
            "one global"
        );
        assert!(
            !matches(
                &world,
                &table,
                (plain, &world.library),
                (plain, &world.program)
            ),
            "two globals of one spelling that hold different values"
        );
        assert!(
            matches(
                &world,
                &table,
                (plain, &world.library),
                (("renamed", None), &world.importer)
            ),
            "an import under a rename"
        );
        // An identifier of the spelling whose scope the table does not have.
        assert!(
            !matches(
                &world,
                &table,
                (("lit.7", Some(8)), &world.program),
                (("lit.7", Some(7)), &world.empty)
            ),
            "an unrelinked identifier of the spelling is the name"
        );
    }
}
