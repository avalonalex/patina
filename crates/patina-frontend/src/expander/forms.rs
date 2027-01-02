//! Expressions, and the core forms.

use std::collections::HashMap;
use std::rc::Rc;

use patina_core::scope_trace::Op;
use patina_core::walk::MAX_FORM_DEPTH;
use patina_core::{CoreExprKind, CoreForm, ScopeSet, Syntax, Value};

use super::body::wrong_count;
use super::place::{At, Form};
use super::{Build, Expander, Head, Meant, Stand, Task, invalid};
use crate::desugarer::{DesugarError, Result};

impl<'gc> Expander<'_, '_, 'gc> {
    pub(super) fn expression(&mut self, form: &mut Form<'gc>, stand: Stand) -> Result<()> {
        let written = (stand == Stand::Late).then(|| form.clone());
        let head = self.head(form)?;
        // At the use that made it, which is what has to move.
        if let (Head::Core(CoreForm::Define | CoreForm::DefineSyntax), Some(written)) =
            (&head, written)
        {
            let message = "a macro that makes a definition has to be defined above its use";
            return invalid(message).map_err(|error| self.blame(error, &written));
        }
        match head {
            Head::Datum => self.datum(form),
            Head::Name(meant) => {
                let reference = self
                    .names
                    .reference(self.cx, &form.syntax, meant, Op::Get)?;
                let source = self.location(form);
                self.push_reference(reference, source);
                Ok(())
            }
            Head::Call(head) => self.call(form, head, stand),
            Head::Core(core) => self.core_form(core, form, stand),
        }
    }

    fn push_reference(
        &mut self,
        reference: super::Reference,
        source: Option<patina_core::SourceLocation>,
    ) {
        let super::Reference { name, scopes, link } = reference;
        self.push(CoreExprKind::linked_var(name, scopes, link), source);
    }

    /// What stands for itself.
    fn datum(&mut self, form: &Form<'gc>) -> Result<()> {
        let datum = form.syntax.datum();
        let cx = &*self.cx;
        let constant = datum.is_fixnum()
            || datum.is_char()
            || datum.is_boolean()
            || datum.is_null()
            || datum == Value::UNSPECIFIED
            || datum == Value::EOF
            || datum.is_string()
            || datum.is_vector()
            || cx.is_number(datum)
            || cx.is_bytevector(datum);
        if !constant {
            return invalid("Cannot desugar unknown tagged value type");
        }
        let datum = self.quoted(&form.syntax);
        let literal = self.cx.literals.add(datum);
        let source = self.location(form);
        self.push(CoreExprKind::Literal(literal), source);
        Ok(())
    }

    /// Have `parts` of `form` expanded, the first one first.
    fn push_parts(&mut self, form: &Form<'gc>, parts: &[Syntax<'gc>], stand: Stand) {
        let parts = parts.iter().rev();
        (self.tasks).extend(parts.map(|part| Task::Expression(form.part(*part), stand)));
    }

    fn call(&mut self, form: &Form<'gc>, head: Option<Meant<'gc>>, stand: Stand) -> Result<()> {
        let parts = self.list(&form.syntax)?;
        let source = self.location(form);
        let operands = parts.len() - 1;
        if let Some(meant) = head {
            if operands >= 2 && self.names.is_apply(self.cx, &parts[0], meant) {
                let build = Build::Apply(operands - 1);
                self.tasks.push(Task::Build(build, source));
                self.push_parts(form, &parts[1..], stand.inside());
                return Ok(());
            }
            // It was looked up just now.
            let reference = self.names.reference(self.cx, &parts[0], meant, Op::Get)?;
            let at = self.location(&form.part(parts[0]));
            self.push_reference(reference, at);
        }
        self.tasks.push(Task::Build(Build::Call(operands), source));
        self.push_parts(form, &parts[1..], stand.inside());
        if head.is_none() {
            self.push_parts(form, &parts[..1], stand.inside());
        }
        Ok(())
    }

    fn core_form(&mut self, core: CoreForm, form: &Form<'gc>, stand: Stand) -> Result<()> {
        match core {
            CoreForm::Quote => {
                let [datum] = self.operands(form)?[..] else {
                    return Err(self.miscounted(form, core, "1"));
                };
                let datum = self.quoted(&datum);
                let literal = self.cx.literals.add(datum);
                let source = self.location(form);
                self.push(CoreExprKind::Quote(literal), source);
            }
            CoreForm::Quasiquote => {
                let [template] = self.operands(form)?[..] else {
                    return Err(self.miscounted(form, core, "1"));
                };
                self.quasiquote(form, &template, stand)?;
            }
            CoreForm::Lambda => {
                let (_, operands) = self.uncons(&form.syntax).expect("a form with a head");
                let count = self.list(&operands)?.len();
                let Some((formals, body)) = self.uncons(&operands) else {
                    return invalid("lambda requires formals and body");
                };
                if count == 1 {
                    return Err(DesugarError::EmptyBody("lambda".to_string()));
                }
                let source = self.location(form);
                self.procedure(form, &formals, &body, source)?;
            }
            CoreForm::If => {
                let parts = self.operands(form)?;
                if !matches!(parts.len(), 2 | 3) {
                    return Err(self.miscounted(form, core, "2 or 3"));
                }
                let source = self.location(form);
                self.tasks.push(Task::Build(Build::If, source));
                if parts.len() == 2 {
                    let nothing = super::Waiting::Nothing(None);
                    self.tasks.push(Task::Finish(nothing, stand));
                }
                self.push_parts(form, &parts, stand.inside());
            }
            CoreForm::Set => {
                let [variable, value] = self.operands(form)?[..] else {
                    return Err(self.miscounted(form, core, "2"));
                };
                if self.cx.identifier_in(&variable).is_none() {
                    return invalid("set! requires a symbol as first argument");
                }
                let meant = self.names.meaning(self.cx, &variable);
                let reference = self.names.reference(self.cx, &variable, meant, Op::Set)?;
                let source = self.location(&form.part(variable));
                self.tasks.push(Task::Build(Build::Set(reference), source));
                self.push_parts(form, &[value], stand.inside());
            }
            CoreForm::Define | CoreForm::DefineSyntax => match stand {
                Stand::Loose => self.scan_whole(form, false)?,
                Stand::Late => unreachable!("refused where it was found"),
                Stand::Operand => {
                    return invalid(format!(
                        "cannot define {} in an expression: a definition belongs at top level or \
                         in a body, such as that of `(let () ...)`",
                        self.what_it_defines(form)
                    ));
                }
            },
            CoreForm::Begin
            | CoreForm::BeginFirst
            | CoreForm::CondExpand
            | CoreForm::Include
            | CoreForm::IncludeCi => {
                if stand == Stand::Loose {
                    return self.scan_whole(form, false);
                }
                let parts = self.parts_in_place(core, form)?;
                let parts = parts.expect("these have parts that take their place");
                if parts.is_empty() {
                    self.push_unspecified();
                    return Ok(());
                }
                let source = self.location(form);
                (self.tasks).push(Task::Build(Build::Begin(parts.len()), source));
                let parts = parts.into_iter().rev();
                (self.tasks).extend(parts.map(|part| Task::Expression(part, stand)));
            }
            CoreForm::LetSyntax
            | CoreForm::LetrecSyntax
            | CoreForm::SplicingLetSyntax
            | CoreForm::SplicingLetrecSyntax => {
                let parts = self.local_keywords(core, form, false)?;
                let source = self.location(form);
                self.local_body(parts, source)?;
            }
            CoreForm::Import => return invalid("import is only allowed at top level"),
            CoreForm::SyntaxError => return self.syntax_error(form),
            CoreForm::Expand => return invalid("expand is not supported in executable code"),
            CoreForm::IdentifierPosition => self.identifier_position(form)?,
            CoreForm::IdentifierMarks => self.identifier_marks(form)?,
            core => {
                debug_assert!(!core.is_dispatching(), "`{core}` has no case here");
                return invalid(format!("invalid use of auxiliary syntax: {core}"));
            }
        }
        Ok(())
    }

    /// The error of a form that has too few parts or too many.
    fn miscounted(&self, form: &Form<'gc>, core: CoreForm, expected: &str) -> DesugarError {
        let count = self.operands(form).map_or(0, |parts| parts.len());
        wrong_count(core.name(), expected, count)
    }

    /// The forms of the clause that a `cond-expand` comes to.
    pub(super) fn chosen_clause(&mut self, form: &Form<'gc>) -> Result<Vec<Form<'gc>>> {
        use crate::cond_expand::{evaluate_feature_requirement_tagged, library_available};

        let clauses = self.operands(form)?;
        if clauses.is_empty() {
            return invalid("cond-expand requires at least one clause");
        }
        let instance = self.cx.instance();
        let features = instance.features_and_close().clone();
        let can_load = |name: &[String]| library_available(instance, name);
        for (place, clause) in clauses.iter().enumerate() {
            let parts = self.list(clause)?;
            let Some((requirement, forms)) = parts.split_first() else {
                return invalid("cond-expand clause cannot be empty");
            };
            // Its words are read by name.
            let requirement = self.plain(requirement);
            if self.cx.get_symbol_name(requirement) == Some("else") {
                if place + 1 != clauses.len() {
                    return invalid("cond-expand: else clause must be last");
                }
            } else {
                let met =
                    evaluate_feature_requirement_tagged(requirement, self.cx, &features, &can_load);
                let met = met.map_err(|error| {
                    DesugarError::InvalidSyntax(format!(
                        "cond-expand: invalid feature requirement: {error}"
                    ))
                })?;
                if !met {
                    continue;
                }
            }
            return Ok(forms.iter().map(|part| form.part(*part)).collect());
        }
        invalid("cond-expand: no matching clause")
    }

    /// The forms of the files that an `include` names, which are the program's
    /// own text at this place, be it a macro that names them.
    pub(super) fn included(&mut self, form: &Form<'gc>, fold_case: bool) -> Result<Vec<Form<'gc>>> {
        let filenames = self.operands(form)?;
        if filenames.is_empty() {
            return invalid("include requires at least one filename");
        }
        // A file that includes itself: the form that says so, and not the first
        // of the file.
        if form.depth + 1 >= MAX_FORM_DEPTH {
            return Err(self.too_deep(&form.syntax));
        }
        let (outer, mut all) = (self.outer, Vec::new());
        for filename in filenames {
            let filename = filename.datum();
            let mut read = || outer.included_file(filename, self.cx, fold_case);
            let (path, forms) = match &form.at.file {
                Some(file) => outer.beside(file, &mut read),
                None => read(),
            }?;
            // `Desugarer::beside` has why one without a directory counts for
            // nothing.
            let says = path.parent().is_some_and(|d| !d.as_os_str().is_empty());
            let at = Rc::new(At {
                text: form.at.text,
                step: form.at.step.clone(),
                file: match says {
                    true => Some(path.into()),
                    false => form.at.file.clone(),
                },
            });
            all.extend(forms.iter().map(|datum| Form {
                syntax: self.cx.wrap_syntax_as(*datum, &at.text),
                at: Rc::clone(&at),
                depth: form.depth + 1,
            }));
        }
        Ok(all)
    }

    fn syntax_error(&mut self, form: &Form<'gc>) -> Result<()> {
        let parts = self.operands(form)?;
        let Some((message, irritants)) = parts.split_first() else {
            return invalid("syntax-error requires at least a message argument");
        };
        let message = self.plain(message);
        let message =
            (self.cx.get_string_contents(message)).unwrap_or_else(|| self.cx.format(message));
        let irritants = irritants.iter().map(|part| self.written(part));
        let all: Vec<_> = std::iter::once(message).chain(irritants).collect();
        invalid(format!("syntax-error: {}", all.join(" ")))
    }

    // ---- What the record and typed libraries ask about identifiers.

    /// `(%identifier-position wanted fields)`: the place among `fields` of the
    /// identifier that `wanted` is, or is most like. A list for a list.
    ///
    /// It is the one that is `bound-identifier=?` to it, since a field is named
    /// and bound nowhere. If there is none, it is one of its name: rather of
    /// its home, rather one that no other identifier is, rather one from no
    /// further outside.
    fn identifier_position(&mut self, form: &Form<'gc>) -> Result<()> {
        let [wanted, fields] = self.operands(form)?[..] else {
            return Err(self.miscounted(form, CoreForm::IdentifierPosition, "2"));
        };
        let several = wanted.datum().is_pair() || wanted.datum().is_null();
        let wanted = match several {
            true => self.list(&wanted)?,
            false => vec![wanted],
        };
        let fields = self.list(&fields)?;
        if let Some(other) =
            (fields.iter().chain(&wanted)).find(|field| self.cx.identifier_in(field).is_none())
        {
            return invalid(format!(
                "Field name must be a symbol, got {}",
                self.written(other)
            ));
        }
        let cx = &*self.cx;
        let itself = |wanted: &Syntax<'gc>| {
            let mut fields = fields.iter();
            fields.position(|field| cx.bound_identifiers_equal(field, wanted))
        };
        let found: Vec<Option<usize>> = wanted.iter().map(itself).collect();
        let most_like = |wanted: &Syntax<'gc>| {
            let marks = cx.marks_of(wanted);
            let named = fields.iter().enumerate();
            let named = named.filter(|(_, field)| field.datum() == wanted.datum());
            // `max_by_key` takes the last of equals, and the first is wanted.
            let best = named.rev().max_by_key(|(place, field)| {
                let taken = found.contains(&Some(*place));
                let from_outside = cx.marks_of(field).is_subset_of(&marks);
                (field.home() == wanted.home(), !taken, !from_outside)
            });
            best.map(|(place, _)| place)
        };
        let places = wanted.iter().zip(&found).map(|(wanted, itself)| {
            let place = itself.or_else(|| most_like(wanted));
            place.map_or(Value::FALSE, |place| Value::fixnum(place as i64))
        });
        let places: Vec<_> = places.collect();
        let places = match several {
            true => cx.list_from_iter(places),
            false => places[0],
        };
        let places = self.cx.literals.add(places);
        let source = self.location(form);
        self.push(CoreExprKind::Literal(places), source);
        Ok(())
    }

    /// `(%identifier-marks datum)`: `(same . datum)`, where a number stands in
    /// `datum` for each identifier that a macro put there, and `same` says
    /// which of those mean what another name here does: a pair of the number
    /// and that name, or the number of an earlier one.
    fn identifier_marks(&mut self, form: &Form<'gc>) -> Result<()> {
        let [datum] = self.operands(form)?[..] else {
            return Err(self.miscounted(form, CoreForm::IdentifierMarks, "1"));
        };
        let mut numbered: Vec<Syntax<'gc>> = Vec::new();
        let datum = self.marked(&datum, &mut numbered);
        let mut others: HashMap<Value<'gc>, Vec<(i64, Syntax<'gc>)>> = HashMap::new();
        let mut same = Vec::new();
        for (number, id) in (0..).zip(&numbered) {
            let name = id.datum();
            let others = others.entry(name).or_default();
            let here = self.cx.wrap_syntax_as(name, &form.at.text);
            let equal = |other: &Syntax<'gc>| {
                use patina_macros::syntax_rules::Meanings;
                self.names.same_binding(self.cx, other, id)
            };
            let other = match equal(&here) {
                true => Some(name),
                false => {
                    let first = others.iter().find(|(_, other)| equal(other));
                    first.map(|(number, _)| Value::fixnum(*number))
                }
            };
            match other {
                Some(other) => same.push(self.cx.alloc_pair(Value::fixnum(number), other)),
                None => others.push((number, *id)),
            }
        }
        let same = self.cx.list_from_iter(same);
        let answer = self.cx.alloc_pair(same, datum);
        let answer = self.cx.literals.add(answer);
        let source = self.location(form);
        self.push(CoreExprKind::Quote(answer), source);
        Ok(())
    }

    /// `root` as data, with a number for each identifier that has a mark, from
    /// the right, as the other expander numbers them. Shared and circular
    /// parts stay so.
    fn marked(&self, root: &Syntax<'gc>, numbered: &mut Vec<Syntax<'gc>>) -> Value<'gc> {
        let cx = &*self.cx;
        let mut numbers: HashMap<(Value<'gc>, ScopeSet), i64> = HashMap::new();
        let mut copies: HashMap<Syntax<'gc>, Value<'gc>> = HashMap::new();
        let whole = cx.alloc_vector_fill(1, Value::UNSPECIFIED);
        // What is to be put where: in a vector, or in a pair, at 0 or at 1.
        let mut left = vec![(*root, whole, 0)];
        while let Some((syntax, outer, place)) = left.pop() {
            let datum = syntax.datum();
            let copy = if cx.identifier_in(&syntax).is_some() {
                let marks = cx.marks_of(&syntax);
                match marks.is_empty() {
                    true => datum,
                    false => Value::fixnum(*numbers.entry((datum, marks)).or_insert_with(|| {
                        numbered.push(syntax);
                        numbered.len() as i64 - 1
                    })),
                }
            } else if let Some(copy) = copies.get(&syntax) {
                *copy
            } else if let Some((car, cdr)) = cx.try_pair(datum) {
                let copy = cx.alloc_pair(Value::UNSPECIFIED, Value::NULL);
                copies.insert(syntax, copy);
                left.push((cx.syntax_part(&syntax, car), copy, 0));
                left.push((cx.syntax_part(&syntax, cdr), copy, 1));
                copy
            } else if datum.is_vector() {
                let elements = cx.vector_elements(datum);
                let copy = cx.alloc_vector_fill(elements.len(), Value::UNSPECIFIED);
                copies.insert(syntax, copy);
                let parts = elements.iter().enumerate();
                left.extend(parts.map(|(i, y)| (cx.syntax_part(&syntax, y), copy, i)));
                copy
            } else {
                datum
            };
            match (outer.is_pair(), place) {
                (true, 0) => cx.set_car(outer, copy),
                (true, _) => cx.set_cdr(outer, copy),
                (false, _) => cx.vector_set(outer, place, copy),
            };
        }
        cx.vector_ref(whole, 0)
    }
}
