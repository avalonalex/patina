//! The forms of a library (`SYNTAX_CASE_DESIGN.md`, "Libraries, programs and
//! `eval`").
//!
//! All of them are read before the first is finished ([`read`]), so that what
//! one defines holds for those above it too. Then each is finished, compiled
//! and run before the next is ([`finish`]).
//!
//! What runs between two forms is the library's own code, which may collect.
//! So nothing waits as a value of a context: a form is kept in [`Kept`], behind
//! handles, which are roots. They go when the loader lets go of the library,
//! also if it fails or is left.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::rc::Rc;

use patina_core::{CoreExpr, Owned, ScopeSet, Value};

use super::body::{Definition, Waiting};
use super::place::{At, Form, Step};
use super::{Expander, Stand, Stop, Task, drive};
use crate::desugarer::{Desugarer, FormCx, Result};

/// A library whose forms have been read.
pub(crate) struct Library {
    waiting: VecDeque<Kept>,
    /// The variables that it defines.
    names: HashSet<Rc<str>>,
    /// Those that a macro introduced and whose names are keywords until their
    /// definitions run ([`super::names::Names::variables_over_keywords`]).
    variables: Vec<Owned>,
    /// Every variable that a macro introduced, by its name and its marks.
    pub(crate) introduced: Vec<(Rc<str>, ScopeSet)>,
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

/// Read the `forms` of a library.
pub(crate) fn read<'gc>(
    outer: &Desugarer<'_>,
    forms: &[Value<'gc>],
    cx: &mut FormCx<'_, 'gc>,
) -> Result<Library> {
    let mut expander = Expander::new(outer, cx);
    let forms = forms.iter().map(|form| expander.written_form(*form));
    let forms = forms.rev().collect();
    expander.tasks.push(expander.library_scan(forms));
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
        Kept {
            syntax: expander.cx.hold_syntax(&form.syntax),
            at,
            depth: form.depth,
            defines,
        }
    };
    let mut introduced = Vec::new();
    let waiting = waiting.into_iter().filter_map(|waiting| match waiting {
        Waiting::Expression(form) => Some(keep(form, false)),
        Waiting::Definition(Definition {
            form, name, scopes, ..
        }) => {
            if !scopes.is_empty() {
                introduced.push((name, scopes));
            }
            Some(keep(form, true))
        }
        // There is nothing to run.
        Waiting::Nothing(_) | Waiting::Made(_) => None,
    });
    let waiting = waiting.collect();
    let variables = expander.names.variables_over_keywords(expander.cx);
    let variables = variables.into_iter().map(|one| expander.cx.hold(one));
    Ok(Library {
        waiting,
        variables: variables.collect(),
        introduced,
        names: outer.declarations.borrow_mut().take_names(),
    })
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
    let names = std::mem::take(&mut library.names);
    outer.declarations.borrow_mut().put_names(names);
    let mut expander = Expander::new(outer, cx);
    let variables = library.variables.iter().map(|one| expander.cx.held(one));
    expander.names.know_variables(variables);
    let waiting = match kept.defines {
        true => Waiting::Definition(expander.defined(form)?),
        false => Waiting::Expression(form),
    };
    expander.tasks.push(Task::Finish(waiting, Stand::Operand));
    let Stop::Done(code) = drive(&mut expander)? else {
        unreachable!("a form that is finished gives code");
    };
    library.names = outer.declarations.borrow_mut().take_names();
    Ok(Some(code))
}
