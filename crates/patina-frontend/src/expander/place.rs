//! Where a form stands, and what an error calls that place.
//!
//! Nothing is written into what a macro makes to say where it came from. Each
//! form goes with the steps that it came out of ([`Step`]), and its newest
//! mark says which of them made it. So its place is found when it is asked
//! for: that of the use for a list that a macro made, and its own in the
//! macro's text for a name.

use std::cell::OnceCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use patina_core::source_document::ExpansionChain;
use patina_core::{CompiledMacro, Scope, ScopeId, SourceLocation, Syntax, Value};

use super::Expander;

/// A form that the expander has to look at.
#[derive(Clone)]
pub(super) struct Form<'gc> {
    pub(super) syntax: Syntax<'gc>,
    pub(super) at: Rc<At<'gc>>,
    /// The forms around it, and the steps that led to it, which count together
    /// against `walk::MAX_FORM_DEPTH`.
    pub(super) depth: usize,
}

/// What the forms at one place have in common.
pub(super) struct At<'gc> {
    /// What the program's own text has here, in the forms of a file that is
    /// included: the scopes of what is around it, and the home of the
    /// namespace that is being expanded.
    pub(super) text: Syntax<'gc>,
    /// The step that they came out of, the newest.
    pub(super) step: Option<Rc<Step<'gc>>>,
    /// The file that they were read from, if it was included.
    pub(super) file: Option<Rc<Path>>,
}

/// A use of a macro, for what it made.
pub(super) struct Step<'gc> {
    /// The end of the step, which is the newest mark on what the macro put in.
    end: ScopeId,
    macro_name: Rc<str>,
    /// The macros that wrote the macro.
    written_by: Option<ExpansionChain>,
    used: Syntax<'gc>,
    used_at: Rc<At<'gc>>,
    /// The macros from the outermost step to this one, once asked for.
    chain: OnceCell<ExpansionChain>,
}

impl<'gc> Form<'gc> {
    /// `part` of this form.
    pub(super) fn part(&self, part: Syntax<'gc>) -> Self {
        Form {
            syntax: part,
            at: Rc::clone(&self.at),
            depth: self.depth + 1,
        }
    }

    /// What `mac` made of this form, in the step that ended with `end`.
    pub(super) fn made_into(&self, made: Syntax<'gc>, mac: &CompiledMacro, end: Scope) -> Self {
        let step = Step {
            end: end.id(),
            macro_name: Rc::clone(&mac.name),
            written_by: mac.written_by.clone(),
            used: self.syntax,
            used_at: Rc::clone(&self.at),
            chain: OnceCell::new(),
        };
        Form {
            syntax: made,
            at: Rc::new(At {
                text: self.at.text,
                step: Some(Rc::new(step)),
                file: self.at.file.clone(),
            }),
            depth: self.depth + 1,
        }
    }
}

impl<'gc> At<'gc> {
    /// The steps that lead here, the newest first.
    fn steps(&self) -> impl Iterator<Item = &Step<'gc>> {
        std::iter::successors(self.step.as_deref(), |step| step.used_at.step.as_deref())
    }
}

impl Drop for Step<'_> {
    /// Steps are as many as the macros that led to one another: let go of them
    /// one at a time, as `ExpansionChain` is.
    fn drop(&mut self) {
        let mut next = Rc::get_mut(&mut self.used_at).and_then(|at| at.step.take());
        while let Some(step) = next {
            next = Rc::into_inner(step).and_then(|mut step| {
                let at = Rc::get_mut(&mut step.used_at);
                at.and_then(|at| at.step.take())
            });
        }
    }
}

impl<'gc> Expander<'_, '_, 'gc> {
    /// Where `form` is, for an error and for code that is made of it.
    pub(super) fn location(&self, form: &Form<'gc>) -> Option<SourceLocation> {
        let cx = &*self.cx;
        let (mut syntax, mut at) = (&form.syntax, &form.at);
        // A list that a macro made is at its use.
        while cx.identifier_in(syntax).is_none()
            && let Some(maker) = self.maker(syntax, at)
        {
            (syntax, at) = (&maker.used, &maker.used_at);
        }
        let mut location = cx.syntax_source(syntax)?;
        if let Some(span) = &mut location.span {
            span.expansion_chain = self.chain_of(form);
        }
        Some(location)
    }

    /// The step that made `syntax`, which stands `at`, if one did.
    fn maker<'s>(&self, syntax: &Syntax<'gc>, at: &'s At<'gc>) -> Option<&'s Step<'gc>> {
        at.step.as_ref()?;
        let end = self.cx.made_by(syntax)?;
        // A later step has a later end.
        let mut steps = at.steps().take_while(|step| step.end >= end);
        steps.find(|step| step.end == end)
    }

    /// The macros that `form` came out of, the outermost first. What a macro
    /// made that a macro wrote begins with what led to its definition (#612).
    pub(super) fn chain_of(&self, form: &Form<'gc>) -> Option<ExpansionChain> {
        let step = form.at.step.as_ref()?;
        let maker = self.maker(&form.syntax, &form.at);
        let Some((maker, written_by)) = maker.and_then(|m| Some((m, m.written_by.as_ref()?)))
        else {
            return Some(self.chain(step));
        };
        let steps = form.at.steps();
        let mut since: Vec<_> = steps.take_while(|step| step.end > maker.end).collect();
        since.push(maker);
        let steps = since.into_iter().rev();
        steps.fold(Some(written_by.clone()), |chain, step| {
            Some(self.extended(chain.as_ref(), step))
        })
    }

    /// The macros that led to what `step` made, the outermost first.
    fn chain(&self, step: &Rc<Step<'gc>>) -> ExpansionChain {
        if let Some(chain) = step.chain.get() {
            return chain.clone();
        }
        let mut without = vec![step];
        let mut outer = None;
        while let Some(next) = &without[without.len() - 1].used_at.step {
            outer = next.chain.get().cloned();
            if outer.is_some() {
                break;
            }
            without.push(next);
        }
        for step in without.into_iter().rev() {
            let chain = self.extended(outer.as_ref(), step);
            outer = Some(step.chain.get_or_init(|| chain).clone());
        }
        outer.expect("a step has a chain")
    }

    fn extended(&self, chain: Option<&ExpansionChain>, step: &Step<'gc>) -> ExpansionChain {
        ExpansionChain::extend(chain, Arc::from(&*step.macro_name), self.outer.form.get())
    }

    /// `syntax` as it was written, for a message.
    pub(super) fn written(&self, syntax: &Syntax<'gc>) -> String {
        self.cx.format(self.plain(syntax))
    }

    /// `syntax` as data, in a copy of its own.
    pub(super) fn plain(&self, syntax: &Syntax<'gc>) -> Value<'gc> {
        self.cx
            .strip_syntax(syntax.datum(), &mut Default::default())
    }
}
