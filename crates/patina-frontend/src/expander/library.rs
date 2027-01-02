//! The forms of a library (`SYNTAX_CASE_DESIGN.md`, "Libraries, programs and
//! `eval`").
//!
//! All of them are read before the first is finished ([`read`]), so that what
//! one defines holds for those above it too. Then each is finished, compiled
//! and run before the next is ([`finish`]).
//!
//! The load may collect after each that is read and after each that has run. So
//! nothing waits as a value of a context: a form is kept in [`Kept`], behind
//! handles, which are roots. They go when the loader lets go of the library,
//! also if it fails or is left.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::rc::Rc;

use patina_core::{CoreExpr, Owned, ScopeSet, Value};

use super::body::Waiting;
use super::place::{At, Form, Step};
use super::{Expander, Stand, Stop, Task, drive};
use crate::desugarer::{Desugarer, FormCx, Result};

/// A library whose forms are read, and then finished.
#[derive(Default)]
pub(crate) struct Library {
    waiting: VecDeque<Kept>,
    /// The variables that it defines.
    names: HashSet<Rc<str>>,
    /// Those that a macro introduced and whose names are keywords until their
    /// definitions run ([`super::names::Names::variables_over_keywords`]).
    variables: Vec<Owned>,
}

/// A form that waits.
struct Kept {
    syntax: Owned,
    at: Rc<KeptAt>,
    depth: usize,
    /// Whether it defines a variable, which has been bound.
    defines: bool,
}

/// An [`At`].
struct KeptAt {
    text: Owned,
    step: Option<Rc<Step>>,
    file: Option<Rc<Path>>,
}

impl Library {
    /// An expander that knows what the forms read so far have defined, which
    /// [`Library::put_back`] has to be told when it is done.
    fn expander<'a, 'cx, 'gc>(
        &mut self,
        outer: &'a Desugarer<'a>,
        cx: &'a mut FormCx<'cx, 'gc>,
    ) -> Expander<'a, 'cx, 'gc> {
        let names = std::mem::take(&mut self.names);
        outer.declarations.borrow_mut().put_names(names);
        let expander = Expander::new(outer, cx);
        let variables = self.variables.iter().map(|one| expander.cx.held(one));
        expander.names.know_variables(variables);
        expander
    }

    fn put_back(&mut self, outer: &Desugarer<'_>) {
        self.names = outer.declarations.borrow_mut().take_names();
    }
}

/// Read `form`, the next of `library`. The answer is the variables that macros
/// introduced in it, by their names and marks, whose definitions wait.
pub(crate) fn read<'gc>(
    outer: &Desugarer<'_>,
    library: &mut Library,
    form: Value<'gc>,
    cx: &mut FormCx<'_, 'gc>,
) -> Result<Vec<(Rc<str>, ScopeSet)>> {
    let mut expander = library.expander(outer, cx);
    let form = expander.written_form(form);
    expander.tasks.push(expander.library_scan(form));
    let Stop::Read(waiting) = drive(&mut expander)? else {
        unreachable!("the scan of a library ends with what waits");
    };
    let mut last: Option<(Rc<At<'gc>>, Rc<KeptAt>)> = None;
    let mut keep = |form: Form<'gc>, defines| {
        // Forms that stand together have their place in common.
        let at = match &last {
            Some((at, kept)) if Rc::ptr_eq(at, &form.at) => Rc::clone(kept),
            _ => {
                let kept = Rc::new(KeptAt {
                    text: expander.cx.hold_syntax(&form.at.text),
                    step: form.at.step.clone(),
                    file: form.at.file.clone(),
                });
                last = Some((Rc::clone(&form.at), Rc::clone(&kept)));
                kept
            }
        };
        library.waiting.push_back(Kept {
            syntax: expander.cx.hold_syntax(&form.syntax),
            at,
            depth: form.depth,
            defines,
        });
    };
    let mut introduced = Vec::new();
    for waiting in waiting {
        match waiting {
            Waiting::Expression(form) => keep(form, false),
            Waiting::Definition(definition) => {
                // The name can have become a keyword since, and is that until
                // the definition runs.
                if !definition.scopes.is_empty() && expander.still_introduces(&definition) {
                    introduced.push((definition.name, definition.scopes));
                }
                keep(definition.form, true);
            }
            // There is nothing to run.
            Waiting::Nothing(_) | Waiting::Made(_) => {}
        }
    }
    let variables = expander.names.variables_over_keywords(expander.cx);
    let variables = variables.into_iter().map(|one| expander.cx.hold(one));
    library.variables = variables.collect();
    library.put_back(outer);
    Ok(introduced)
}

/// The code of the next form of `library`, or `None` after the last.
pub(crate) fn finish(
    outer: &Desugarer<'_>,
    library: &mut Library,
    cx: &mut FormCx<'_, '_>,
) -> Result<Option<CoreExpr>> {
    let Some(kept) = library.waiting.pop_front() else {
        return Ok(None);
    };
    let form = Form {
        syntax: cx.held_syntax(&kept.syntax),
        at: Rc::new(At {
            text: cx.held_syntax(&kept.at.text),
            step: kept.at.step.clone(),
            file: kept.at.file.clone(),
        }),
        depth: kept.depth,
    };
    let mut expander = library.expander(outer, cx);
    let waiting = match kept.defines {
        true => Waiting::Definition(expander.defined(form)?),
        false => Waiting::Expression(form),
    };
    expander.tasks.push(Task::Finish(waiting, Stand::Late));
    let Stop::Done(code) = drive(&mut expander)? else {
        unreachable!("a form that is finished gives code");
    };
    library.put_back(outer);
    Ok(Some(code))
}
