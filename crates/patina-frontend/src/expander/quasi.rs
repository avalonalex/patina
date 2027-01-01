//! `quasiquote`: what a template builds (`patina_core::QuasiTemplate`), with
//! the rules of `desugarer/quasiquote.rs`, which says where each comes from.
//!
//! The template is read at once. An unquoted expression in it is ordinary
//! code, and is expanded after that, in order. Until then a place is kept for
//! it, and [`fill`] puts it there.

use std::collections::HashSet;
use std::rc::Rc;

use patina_core::walk::{MAX_FORM_DEPTH, ensure_sufficient_stack, ensure_sufficient_stack_if};
use patina_core::{
    CoreExpr, CoreExprKind, CoreForm, Lit, QuasiConstructor, QuasiTemplate, Syntax, Value,
};

use super::place::Form;
use super::{Build, Expander, Meant, Stand, Task, invalid};
use crate::desugarer::Result;

/// Put `made` into the places that are kept in `template`, in order.
pub(super) fn fill(template: &mut QuasiTemplate, made: &mut impl Iterator<Item = CoreExpr>) {
    let nested = matches!(template, QuasiTemplate::Build(..));
    ensure_sufficient_stack_if(nested, || match template {
        QuasiTemplate::Datum(_) => {}
        QuasiTemplate::Unquoted(place) => {
            *place = Rc::new(made.next().expect("an expression for each place"));
        }
        QuasiTemplate::Build(_, parts) => parts.iter_mut().for_each(|part| fill(part, made)),
    })
}

/// What a template has found so far.
struct Reading<'gc> {
    /// What is unquoted in it, from left to right.
    unquoted: Vec<Syntax<'gc>>,
    /// The pairs and vectors that are being read.
    open: HashSet<Value<'gc>>,
    /// What stands in the places that are kept.
    place: Rc<CoreExpr>,
}

impl<'gc> Expander<'_, '_, 'gc> {
    pub(super) fn quasiquote(
        &mut self,
        form: &Form<'gc>,
        template: &Syntax<'gc>,
        stand: Stand,
    ) -> Result<()> {
        let mut reading = Reading {
            unquoted: Vec::new(),
            open: HashSet::new(),
            place: CoreExpr::rc(CoreExprKind::Literal(Lit::UNSPECIFIED)),
        };
        let template = self.quasi(template, 0, &mut reading)?;
        let build = Build::Quasiquote(template, reading.unquoted.len());
        let source = self.location(form);
        self.tasks.push(Task::Build(build, source));
        let unquoted = reading.unquoted.into_iter().rev();
        (self.tasks).extend(unquoted.map(|part| Task::Expression(form.part(part), stand.inside())));
        Ok(())
    }

    /// `x` inside so many more `quasiquote`s than `unquote`s.
    fn quasi(
        &mut self,
        x: &Syntax<'gc>,
        level: usize,
        reading: &mut Reading<'gc>,
    ) -> Result<QuasiTemplate> {
        let datum = x.datum();
        if !datum.is_pair() && !datum.is_vector() {
            return Ok(QuasiTemplate::Datum(self.cx.literals.add(datum)));
        }
        if reading.open.len() >= MAX_FORM_DEPTH {
            return Err(self.too_deep(x));
        }
        if !reading.open.insert(datum) {
            return circular();
        }
        let read = ensure_sufficient_stack(|| match datum.is_pair() {
            true => self.quasi_form(x, level, reading),
            false => {
                let elements = self.cx.vector_elements(datum);
                let elements = elements.iter().map(|y| self.cx.syntax_part(x, y));
                let elements: Vec<_> = elements.collect();
                let mut row = Row::default();
                for element in &elements {
                    self.quasi_element(element, level, reading, &mut row)?;
                }
                let list = vec![row.finish(None)];
                Ok(QuasiTemplate::Build(QuasiConstructor::ListToVector, list))
            }
        });
        reading.open.remove(&datum);
        read
    }

    /// The marker that `x` is, if it is one.
    fn marker(&self, x: &Syntax<'gc>) -> Option<CoreForm> {
        self.cx.identifier_in(x)?;
        match self.names.meaning(self.cx, x) {
            Meant::Core(
                marker @ (CoreForm::Quasiquote | CoreForm::Unquote | CoreForm::UnquoteSplicing),
            ) => Some(marker),
            _ => None,
        }
    }

    fn quasi_form(
        &mut self,
        x: &Syntax<'gc>,
        level: usize,
        reading: &mut Reading<'gc>,
    ) -> Result<QuasiTemplate> {
        let (first, operands) = self.uncons(x).expect("a pair");
        match self.marker(&first) {
            None => self.quasi_list(x, level, reading),
            Some(CoreForm::Quasiquote) => {
                let inner = self.one_operand("quasiquote", &operands, |count| {
                    format!("quasiquote: a nested template takes one expression, not {count}")
                })?;
                let inner = self.quasi(&inner, level + 1, reading)?;
                Ok(list_of(vec![self.word(CoreForm::Quasiquote), inner]))
            }
            Some(marker) if level == 0 => {
                let keyword = marker.name();
                let what = match marker {
                    CoreForm::Unquote => "an unquote",
                    _ => "a splice",
                };
                let inner = self.one_operand(keyword, &operands, |count| {
                    format!(
                        "{keyword}: a template that is itself {what} takes one expression, not \
                         {count}; several can only be spliced into a list or vector template"
                    )
                })?;
                Ok(reading.unquote(inner))
            }
            // It is written back, and what follows it is one level further out.
            Some(marker) => {
                self.operand_list(marker.name(), &operands)?;
                let operands = match operands.datum().is_null() {
                    true => QuasiTemplate::Datum(Lit::NULL),
                    false => self.quasi_list(&operands, level - 1, reading)?,
                };
                let keyword = list_of(vec![self.word(marker)]);
                Ok(QuasiTemplate::Build(
                    QuasiConstructor::Append,
                    vec![keyword, operands],
                ))
            }
        }
    }

    /// The name that a marker is written back with, whatever the program calls
    /// it.
    fn word(&self, marker: CoreForm) -> QuasiTemplate {
        let word = self.cx.intern_symbol(marker.name());
        QuasiTemplate::Datum(self.cx.literals.add(word))
    }

    fn operand_list(&self, keyword: &str, operands: &Syntax<'gc>) -> Result<Vec<Syntax<'gc>>> {
        match self.cx.syntax_spine(operands) {
            Some((operands, tail)) if tail.datum().is_null() => Ok(operands),
            _ => invalid(format!("{keyword}: operands must be a proper, finite list")),
        }
    }

    fn one_operand(
        &self,
        keyword: &str,
        operands: &Syntax<'gc>,
        refuse: impl FnOnce(usize) -> String,
    ) -> Result<Syntax<'gc>> {
        match self.operand_list(keyword, operands)?[..] {
            [operand] => Ok(operand),
            ref operands => invalid(refuse(operands.len())),
        }
    }

    fn quasi_list(
        &mut self,
        x: &Syntax<'gc>,
        level: usize,
        reading: &mut Reading<'gc>,
    ) -> Result<QuasiTemplate> {
        if self.cx.syntax_spine(x).is_none() {
            return circular();
        }
        let (mut rest, mut row) = (*x, Row::default());
        while let Some((first, more)) = self.uncons(&rest) {
            // `(1 . ,x)` and `(1 unquote x)` are one datum, and the first is
            // what is meant (#1364).
            if self.is_dotted_form(&first, &more, level) {
                break;
            }
            self.quasi_element(&first, level, reading, &mut row)?;
            rest = more;
        }
        let tail = match rest.datum().is_null() {
            true => None,
            false => Some(self.quasi(&rest, level, reading)?),
        };
        Ok(row.finish(tail))
    }

    /// Whether `first` and `more` are the end of a list whose last part was
    /// written after a dot, as `. ,x` is. It has one operand, and a splice is
    /// no such end at the outermost level.
    fn is_dotted_form(&self, first: &Syntax<'gc>, more: &Syntax<'gc>, level: usize) -> bool {
        let one = self.uncons(more).filter(|(_, end)| end.datum().is_null());
        one.is_some()
            && match self.marker(first) {
                Some(CoreForm::UnquoteSplicing) => level > 0,
                marker => marker.is_some(),
            }
    }

    /// An element of a list or vector. An unquotation takes any number of
    /// operands here (R6RS 11.17).
    fn quasi_element(
        &mut self,
        x: &Syntax<'gc>,
        level: usize,
        reading: &mut Reading<'gc>,
        row: &mut Row,
    ) -> Result<()> {
        if level == 0
            && let Some((first, operands)) = self.uncons(x)
            && let Some(marker @ (CoreForm::Unquote | CoreForm::UnquoteSplicing)) =
                self.marker(&first)
        {
            for operand in self.operand_list(marker.name(), &operands)? {
                let place = reading.unquote(operand);
                match marker {
                    CoreForm::Unquote => row.elements.push(place),
                    _ => row.splice(place),
                }
            }
            return Ok(());
        }
        let element = self.quasi(x, level, reading)?;
        row.elements.push(element);
        Ok(())
    }
}

impl<'gc> Reading<'gc> {
    fn unquote(&mut self, x: Syntax<'gc>) -> QuasiTemplate {
        self.unquoted.push(x);
        QuasiTemplate::Unquoted(Rc::clone(&self.place))
    }
}

/// A list that is being built: what is spliced into it, and the elements since.
#[derive(Default)]
struct Row {
    parts: Vec<QuasiTemplate>,
    elements: Vec<QuasiTemplate>,
}

impl Row {
    fn end_run(&mut self) {
        if !self.elements.is_empty() {
            self.parts.push(list_of(std::mem::take(&mut self.elements)));
        }
    }

    fn splice(&mut self, list: QuasiTemplate) {
        self.end_run();
        self.parts.push(list);
    }

    fn finish(mut self, tail: Option<QuasiTemplate>) -> QuasiTemplate {
        self.end_run();
        self.parts.extend(tail);
        match self.parts.len() {
            0 => QuasiTemplate::Datum(Lit::NULL),
            1 => self.parts.pop().expect("there is one"),
            _ => QuasiTemplate::Build(QuasiConstructor::Append, self.parts),
        }
    }
}

fn list_of(elements: Vec<QuasiTemplate>) -> QuasiTemplate {
    QuasiTemplate::Build(QuasiConstructor::List, elements)
}

fn circular<T>() -> Result<T> {
    invalid("quasiquote: a template cannot be circular")
}
