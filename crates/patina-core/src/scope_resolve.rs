//! One rule for what a reference names, among the bindings of its name.
//!
//! It is used in two places: the tree-walker resolves a reference every time it
//! evaluates one, against a chain of [`Environment`]s; the VM resolves each
//! one once, at compile time, against a stack of frames, and renames it so
//! that the rest of the pipeline needs only names. The desugarer asks it of
//! its own environments before either. All of them, and an assignment as much
//! as a read, show their bindings to one [`Choice`], so that they cannot
//! disagree.
//!
//! **The rule** (#1447). A scope is a binding form's or an expansion's
//! ([`ScopeId`]). A binder *captures* a reference ([`ScopeSet::binds`]) if
//! - the reference carries the binder's newest scope, and
//! - both carry the same expansions' scopes up to that one.
//!
//! Of the binders that capture a reference, the one whose newest scope is
//! newest is what it names. Two whose newest scope is the same tie, and the
//! most recent one wins. A binder with no scopes captures every reference, and
//! loses to any other. With none, the caller goes by the name alone.
//!
//! **Why it is right.** The scopes of an identifier in the order they were
//! made are its scopes in the order they were put on it:
//! - a binding form's is made as the form is entered, so it is newer than all
//!   that the syntax in the form carries;
//! - an expansion's is made at the use, so it is newer than all that the
//!   template and the use carry.
//!
//! So where a reference carries a binder's newest scope, the two stood in one
//! binding form, or came out of one expansion, and what each carries below
//! that scope is what it carried as that happened. They are different
//! identifiers of one name exactly if one of them had come out of an expansion
//! by then that the other had not, and the expansions' scopes say so. This is
//! what psyntax asks of the marks at each rib. The binding forms' scopes below
//! decide nothing: they say only how deep each of the two was written. With
//! `syntax-rules` they are the same as well, since what came out of the same
//! expansions has been in the same binding forms. So no program tells this rule
//! from one that compares them too; only the tests of this crate do.
//!
//! **What was here before.** Flatt's rule ("Binding as Sets of Scopes", POPL
//! 2016): a binder captures a reference if the reference carries *all* the
//! binder's scopes, the largest such set wins, and if it does not contain the
//! others the reference is ambiguous, an error. A name that the use of a macro
//! gave it could then capture a reference that the macro's template wrote
//! (#888, #1381), since what stands in the expansion carries the scopes of the
//! use too; and a name of the use bound beside one of the template's was
//! ambiguous (#771). In Racket the use has a scope of its own against that,
//! which Patina has not.
//!
//! [`Environment`]: crate::environment::Environment
//! [`ScopeId`]: crate::scope::ScopeId

use crate::scope::{ScopeId, ScopeSet};

/// The choice of what a reference names.
///
/// The caller shows it the bindings of the name one after another, **most
/// recent first**: innermost environment or frame first, and within one of
/// those the latest binding first, so that a later binding shadows an earlier
/// one. It keeps the best so far, and of that one what the caller asks for: its
/// value, its place, its scope set.
///
/// It copies no scope set and allocates nothing, since the tree-walker makes
/// one at each read of a variable that a macro introduced.
pub struct Choice<'a, T> {
    reference: &'a ScopeSet,
    /// The newest scope of the best binding so far (`None` for one with no
    /// scopes), and what the caller keeps of it.
    best: Option<(Option<ScopeId>, T)>,
    /// What the scope trace wants to know, when it is on.
    trace: Option<Shown>,
}

/// What a `RESOLVE` record of `scope_trace` says of a choice.
#[derive(Default)]
struct Shown {
    /// How many of the bindings shown captured the reference.
    candidates: usize,
    /// The scopes of the best one.
    picked: Option<ScopeSet>,
}

impl<'a, T> Choice<'a, T> {
    /// A choice for a reference at these scopes.
    #[inline]
    pub fn new(reference: &'a ScopeSet) -> Self {
        Choice {
            reference,
            best: None,
            trace: crate::scope_trace::enabled().then(Shown::default),
        }
    }

    /// The scopes of the reference.
    #[inline]
    pub fn reference(&self) -> &'a ScopeSet {
        self.reference
    }

    /// Show the next binding, one at `scopes`. If it is the best so far, `keep`
    /// is asked for what the caller wants of it. Answers whether it captures
    /// the reference.
    #[inline]
    pub fn show(&mut self, scopes: &ScopeSet, keep: impl FnOnce() -> T) -> bool {
        if !scopes.binds(self.reference) {
            return false;
        }
        let newest = scopes.largest().copied();
        // One with the same newest scope came first, so it stays.
        let better = self.best.as_ref().is_none_or(|(best, _)| newest > *best);
        if better {
            self.best = Some((newest, keep()));
        }
        if let Some(shown) = &mut self.trace {
            shown.candidates += 1;
            if better {
                shown.picked = Some(scopes.clone());
            }
        }
        true
    }

    /// Whether no binding still to be shown can win: the best one's newest
    /// scope is the newest of the reference's own. A caller may stop there.
    ///
    /// Never while the scope trace is on, whose record counts every candidate.
    #[inline]
    pub fn is_settled(&self) -> bool {
        self.trace.is_none()
            && self
                .best
                .as_ref()
                .is_some_and(|(newest, _)| newest.as_ref() == self.reference.largest())
    }

    /// What was kept of the binding the reference names, or `None` where no
    /// binding shown captures it.
    #[inline]
    pub fn chosen(self) -> Option<T> {
        self.best.map(|(_, kept)| kept)
    }

    /// Whether a binding was chosen.
    #[inline]
    pub fn is_scoped(&self) -> bool {
        self.best.is_some()
    }

    /// Write this choice's `RESOLVE` record, if the scope trace is on. With no
    /// binding chosen the caller says by `otherwise` how the lookup ended.
    pub fn record(
        &self,
        name: &str,
        op: crate::scope_trace::Op,
        otherwise: crate::scope_trace::Outcome,
    ) {
        let Some(shown) = &self.trace else {
            return;
        };
        let picked = shown.picked.as_ref();
        let outcome = match picked {
            Some(_) => crate::scope_trace::Outcome::Scoped,
            None => otherwise,
        };
        crate::scope_trace::resolve(name, self.reference, shown.candidates, picked, op, outcome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[usize]) -> ScopeSet {
        ids.iter().map(|&id| ScopeId(id)).collect()
    }

    /// What `reference` names among the binders at `scopes`, most recent first:
    /// a place in the list.
    fn named(reference: &[usize], binders: &[&[usize]]) -> Option<usize> {
        let reference = set(reference);
        let mut choice = Choice::new(&reference);
        for (place, scopes) in binders.iter().enumerate() {
            choice.show(&set(scopes), || place);
        }
        choice.chosen()
    }

    #[test]
    fn the_innermost_form_around_the_reference_wins() {
        let forms: &[&[usize]] = &[&[2, 4, 6], &[2, 4], &[2]];
        assert_eq!(named(&[2, 4, 6, 8], forms), Some(0));
        assert_eq!(named(&[2, 4], forms), Some(1));
        assert_eq!(named(&[2], forms), Some(2));
        // In whichever order they are shown.
        assert_eq!(named(&[2, 4, 6], &[&[2], &[2, 4], &[2, 4, 6]]), Some(2));
        assert_eq!(named(&[8], forms), None);
        assert_eq!(named(&[2], &[]), None);
    }

    /// A binder with no scopes, one shown before the ones that have some
    /// included, is what a reference names only where no other captures it.
    #[test]
    fn a_binder_without_scopes_is_the_last_resort() {
        assert_eq!(named(&[2, 4], &[&[], &[2]]), Some(1));
        assert_eq!(named(&[2, 4], &[&[2], &[]]), Some(0));
        assert_eq!(named(&[2, 4], &[&[6], &[]]), Some(1));
        assert_eq!(named(&[], &[&[2], &[]]), Some(1));
    }

    /// Two at the same newest scope are the most recent one's: the later of
    /// two definitions in a body.
    #[test]
    fn of_two_at_one_newest_scope_the_most_recent_wins() {
        assert_eq!(named(&[2, 4], &[&[2, 4], &[2, 4]]), Some(0));
        assert_eq!(named(&[2, 4], &[&[4], &[2, 4]]), Some(0));
        assert_eq!(named(&[2, 4], &[&[2, 4], &[4]]), Some(0));
        assert_eq!(named(&[2, 4], &[&[], &[]]), Some(0));
    }

    /// The programs of #1447, by the scopes their names have. Until then the
    /// first, second and fourth reference of the template named the name from
    /// the use, or were ambiguous.
    #[test]
    fn a_name_that_a_use_gives_a_macro_captures_only_what_the_use_wrote() {
        // #771: (let ((tmp 1)) (lambda (tmp) (list tmp tmp))), the first `tmp`
        // and the first of the list from the template, the others from the use.
        let binders: &[&[usize]] = &[&[2, 4], &[1, 2]];
        assert_eq!(named(&[1, 2, 4], binders), Some(1));
        assert_eq!(named(&[2, 4], binders), Some(0));

        // #888 and #1381: (let ((car 1)) (procedure? car)), the binder from the
        // use and the reference from the template, which means the global.
        assert_eq!(named(&[1, 2], &[&[2]]), None);
        assert_eq!(named(&[2], &[&[2]]), Some(0));

        // `do` with a variable `loop`: a named `let` of the template around it.
        let binders: &[&[usize]] = &[&[2, 4], &[1, 2]];
        assert_eq!(named(&[1, 2, 4], binders), Some(1));

        // `sum-from`: two variables `i` of one template, one form in the other,
        // and a reference that a macro defined between the two makes to the
        // outer one.
        let binders: &[&[usize]] = &[&[1, 2, 4, 6], &[1, 2]];
        assert_eq!(named(&[1, 2, 4, 7], binders), Some(1));
        assert_eq!(named(&[1, 2, 4, 6], binders), Some(0));
    }

    /// A definition that an expansion made is reached by what that expansion
    /// wrote, and by no other expansion of the same macro.
    #[test]
    fn a_definition_of_an_expansion_belongs_to_that_expansion() {
        let binders: &[&[usize]] = &[&[2, 7], &[2, 5]];
        assert_eq!(named(&[2, 5, 8], binders), Some(1));
        assert_eq!(named(&[2, 7], binders), Some(0));
        assert_eq!(named(&[2, 9], binders), None);
        assert_eq!(named(&[2], binders), None);
    }

    /// A reference that a later expansion passed on, or made of what it was
    /// given, still names what it did (triage family 39).
    #[test]
    fn a_later_expansion_does_not_hide_a_binder() {
        assert_eq!(named(&[1, 2, 5, 8, 9], &[&[1, 2]]), Some(0));
        assert_eq!(named(&[1, 2, 5, 8, 9], &[&[1, 2, 5, 8], &[1, 2]]), Some(0));
    }

    /// The choice is settled once nothing still to be shown can win, and not
    /// before.
    #[test]
    fn a_choice_is_settled_by_the_references_newest_scope() {
        let reference = set(&[2, 4]);
        let mut choice = Choice::new(&reference);
        assert!(!choice.is_settled() && !choice.is_scoped());
        assert!(choice.show(&set(&[2]), || "outer"));
        assert!(!choice.is_settled() && choice.is_scoped());
        assert!(!choice.show(&set(&[6]), || "another"));
        assert!(choice.show(&set(&[2, 4]), || "inner"));
        assert!(choice.is_settled());
        assert_eq!(choice.chosen(), Some("inner"));

        // A reference with no scopes, by a binder with none.
        let nowhere = ScopeSet::new();
        let mut choice = Choice::new(&nowhere);
        assert!(!choice.is_settled());
        assert!(choice.show(&nowhere, || ()));
        assert!(choice.is_settled());
    }

    /// The caller keeps something of the best binding alone.
    #[test]
    fn only_a_better_binding_is_kept() {
        let reference = set(&[2, 4]);
        let mut choice = Choice::new(&reference);
        let kept = std::cell::RefCell::new(Vec::new());
        for (name, scopes) in [
            ("a", set(&[2])),
            ("b", set(&[2])),
            ("c", set(&[4])),
            ("d", set(&[2])),
        ] {
            choice.show(&scopes, || kept.borrow_mut().push(name));
        }
        assert_eq!(kept.into_inner(), ["a", "c"]);
    }
}
