//! Where a form stands, and what an error calls that place.
//!
//! Nothing is written into what a macro makes to say where it came from. Each
//! form goes with the steps that it came out of ([`Step`]), and its newest
//! mark says which of them made it. So its place is found when it is asked
//! for: that of the use for a list that a macro made, and its own in the
//! macro's text for a name.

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
    pub(super) step: Option<Rc<Step>>,
    /// The file beside which an `include` among them looks first: the one that
    /// they were read from, if it was included by a path with a directory, and
    /// else the one that holds for the `include` itself.
    pub(super) file: Option<Rc<Path>>,
}

/// A use of a macro, for what it made. It holds no value, so that what waits
/// while a program's code runs can keep it (`library.rs`).
pub(super) struct Step {
    /// The end of the step, which is the newest mark on what the macro put in.
    end: ScopeId,
    macro_name: Rc<str>,
    /// The macros that wrote the macro.
    written_by: Option<ExpansionChain>,
    /// The step that the use came out of.
    outer: Option<Rc<Step>>,
    /// Where the lists are that it made: at its use.
    place: Option<Rc<SourceLocation>>,
    /// The macros from the outermost step to this one.
    chain: ExpansionChain,
    /// The end of the nearest step whose macro a macro wrote, from this one to
    /// the step that made its use, and on.
    written: Option<ScopeId>,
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
}

impl At<'_> {
    /// The steps that lead here, the newest first.
    fn steps(&self) -> impl Iterator<Item = &Step> {
        std::iter::successors(self.step.as_deref(), |step| step.outer.as_deref())
    }
}

impl Drop for Step {
    /// Steps are as many as the macros that led to one another: let go of them
    /// one at a time, as `ExpansionChain` is.
    fn drop(&mut self) {
        let mut next = self.outer.take();
        while let Some(step) = next {
            next = Rc::into_inner(step).and_then(|mut step| step.outer.take());
        }
    }
}

impl<'gc> Expander<'_, '_, 'gc> {
    /// What `mac` made of `form`, in the step that ended with `end`.
    pub(super) fn made_into(
        &self,
        form: &Form<'gc>,
        made: Syntax<'gc>,
        mac: &CompiledMacro,
        end: Scope,
    ) -> Form<'gc> {
        let (end, outer) = (end.id(), form.at.step.clone());
        let maker = self.maker(&form.syntax, &form.at);
        let step = Step {
            end,
            macro_name: Rc::clone(&mac.name),
            written_by: mac.written_by.clone(),
            place: match maker {
                Some(maker) => maker.place.clone(),
                None => self.cx.syntax_source(&form.syntax).map(Rc::new),
            },
            chain: self.extended(outer.as_ref().map(|step| &step.chain), &mac.name),
            written: match &mac.written_by {
                Some(_) => Some(end),
                None => maker.and_then(|maker| maker.written),
            },
            outer,
        };
        Form {
            syntax: made,
            at: Rc::new(At {
                text: form.at.text,
                step: Some(Rc::new(step)),
                file: form.at.file.clone(),
            }),
            depth: form.depth + 1,
        }
    }

    /// Where `form` is, for an error and for code that is made of it.
    pub(super) fn location(&self, form: &Form<'gc>) -> Option<SourceLocation> {
        let maker = match self.cx.identifier_in(&form.syntax) {
            Some(_) => None,
            // A list that a macro made is at its use.
            None => self.maker(&form.syntax, &form.at),
        };
        let mut location = match maker {
            Some(maker) => maker.place.as_deref().cloned()?,
            None => self.cx.syntax_source(&form.syntax)?,
        };
        if let Some(span) = &mut location.span {
            span.expansion_chain = self.chain_of(form);
        }
        Some(location)
    }

    /// The step that made `syntax`, which stands `at`, if one did.
    fn maker<'s>(&self, syntax: &Syntax<'gc>, at: &'s At<'gc>) -> Option<&'s Step> {
        at.step.as_ref()?;
        let end = self.cx.made_by(syntax)?;
        // A later step has a later end.
        let mut steps = at.steps().take_while(|step| step.end >= end);
        steps.find(|step| step.end == end)
    }

    /// The macros that `form` came out of, the outermost first. What a macro
    /// made that a macro wrote begins with what led to its definition (#612),
    /// and so does what came of that.
    pub(super) fn chain_of(&self, form: &Form<'gc>) -> Option<ExpansionChain> {
        let step = form.at.step.as_ref()?;
        let maker = self.maker(&form.syntax, &form.at);
        let Some(first) = maker.and_then(|maker| maker.written) else {
            return Some(step.chain.clone());
        };
        let steps = form.at.steps();
        let steps: Vec<_> = steps.take_while(|step| step.end >= first).collect();
        let before = steps.last().and_then(|step| step.written_by.clone());
        let steps = steps.into_iter().rev();
        steps.fold(before, |chain, step| {
            Some(self.extended(chain.as_ref(), &step.macro_name))
        })
    }

    /// The chain that the macro keeps whose first template is `template`: what
    /// led to its definition. A form that `eval` runs again and again may have
    /// each of its macros write the next. So one that is long by what earlier
    /// forms did starts at this form.
    pub(super) fn chain_to_keep(&self, template: &Form<'gc>) -> Option<ExpansionChain> {
        const LONG: usize = 64;
        let chain = self.chain_of(template)?;
        match &template.at.step {
            Some(step) if chain.len() > LONG => Some(step.chain.clone()),
            _ => Some(chain),
        }
    }

    fn extended(&self, chain: Option<&ExpansionChain>, name: &str) -> ExpansionChain {
        ExpansionChain::extend(chain, Arc::from(name), self.outer.form.get())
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
