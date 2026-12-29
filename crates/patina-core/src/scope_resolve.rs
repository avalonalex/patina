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
//! - an expansion's is put on what its template wrote, which was written
//!   before the use.
//!
//! So where a reference carries a binder's newest scope, it stood in that
//! binding form, and what it carries below that scope is what it carried as
//! the form was entered. The binder was then in the same place. It is another
//! identifier of that name exactly if one of the two had come out of an
//! expansion that the other had not, and the expansions' scopes say so. This
//! is what psyntax asks of the marks at each rib. The binding forms' scopes
//! below decide nothing: they say only how deep each of the two was written.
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
