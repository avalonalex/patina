//! A body: what it defines, and what it does.
//!
//! A definition in a body binds over all of it, the forms before it included
//! (R7RS 5.3.2), and a form does not say what it defines before it is expanded:
//! `define-values` and `define-record-type` are macros, and a program has
//! others. So a body is taken in two steps ([`Desugarer::desugar_body`]).
//!
//! 1. It is **read**, once and from left to right. Each form is expanded until
//!    its head is no macro. A form that splices, as `begin` does, is replaced by
//!    its parts. A `define` binds its name at once and a `define-syntax` its
//!    keyword. The right side of the one waits, and so does an expression.
//! 2. What waits is **desugared**, in order. All that the body defines is bound
//!    by then, so every reference finds it.
//!
//! No form is expanded twice. A macro use that has been expanded stays as it
//! is, whatever the body defines further down: with a macro `m` outside of it,
//! `(m a)` before the body's own `(define (m x) x)` is a use of that macro. An
//! expression is read again in the second step, since its head may be a macro of
//! the body by then. One that makes a definition comes too late, and is refused.
//!
//! chibi, Gauche and Chez read a body in the same order. (An expression above a
//! definition, which R7RS does not allow, is the exception: chibi expands it
//! where it stands, and Chez refuses it.) Until #889 the body was searched for
//! the names it defines first, with expansions that were thrown away, and then
//! desugared form by form. A name that an expansion had introduced could not be
//! entered so, since the next expansion of the same use gave it another scope;
//! and a procedure did not see a macro that the body defines after it (#1515).

use super::*;
use std::collections::HashSet;

/// A form of a body that has been read: its head is no macro.
struct Waiting<'a, 'gc> {
    form: Value<'gc>,
    kind: Kind,
    place: Place<'a>,
}

enum Kind {
    /// A `define`, whose name is bound. That is settled: a body that goes on
    /// to define a macro named `define` has not changed it (#1426).
    Definition,
    /// Anything that defines nothing.
    Expression,
    /// A `define-syntax`, whose keyword is bound, or a form that splices
    /// nothing, as `(begin)`. There is no code for it. A body that ends with
    /// one has an unspecified value.
    Nothing,
}

/// What reading a body has come to so far.
struct Reading<'a, 'gc> {
    waiting: Vec<Waiting<'a, 'gc>>,
    /// The names that it defines, each as it is bound.
    defined: HashSet<IdentifierKey>,
    /// Whether the body has been read, and this is one of its expressions, read
    /// again.
    late: bool,
}

/// Whether a form headed by `core` defines something in the body it stands in,
/// or has parts that stand there in its place.
fn defines_or_splices(core: CoreForm) -> bool {
    matches!(
        core,
        CoreForm::Define
            | CoreForm::DefineSyntax
            | CoreForm::Begin
            | CoreForm::CondExpand
            | CoreForm::Include
            | CoreForm::IncludeCi
            | CoreForm::SplicingLetSyntax
            | CoreForm::SplicingLetrecSyntax
    )
}

/// Where in a body a form stands.
#[derive(Clone, Default)]
struct Place<'a> {
    /// The desugarer of the splicing form or of the included file it is in.
    /// `None` where it is in neither: then it is the body's.
    inside: Option<Rc<Desugarer<'a>>>,
    /// The macro use that it came out of, if it came out of one.
    made_by: Option<Rc<MacroUse>>,
}

/// A macro use in the source, for what an expansion of it leaves without a
/// location of its own.
struct MacroUse {
    at: SourceLocation,
    name: Rc<str>,
}

impl<'a> Place<'a> {
    /// The desugarer for a form here, in the body that `body` has entered.
    fn desugarer<'d>(&'d self, body: &'d Desugarer<'a>) -> &'d Desugarer<'a> {
        self.inside.as_deref().unwrap_or(body)
    }

    /// The place of the forms in a part of the body with a desugarer of its own.
    fn inside(&self, desugarer: Desugarer<'a>) -> Self {
        Place {
            inside: Some(Rc::new(desugarer)),
            made_by: self.made_by.clone(),
        }
    }
}

impl<'a> Desugarer<'a> {
    /// Desugar the forms of a body, which `self` has entered: its environment is
    /// a frame of the body's own, and its newest scope is the body's. The scoped
    /// identifiers in `forms` have that scope (`scope_forms`).
    pub(super) fn desugar_body<'gc>(
        &self,
        forms: &[Value<'gc>],
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<Vec<CoreExpr>> {
        let mut reading = Reading {
            waiting: Vec::with_capacity(forms.len()),
            defined: HashSet::new(),
            late: false,
        };
        self.read_forms(forms, &Place::default(), cx, &mut reading)?;
        let read = std::mem::take(&mut reading.waiting);
        reading.late = true;

        let mut body = Vec::with_capacity(read.len());
        let mut ends_with_nothing = false;
        for waiting in read {
            match waiting.kind {
                Kind::Expression => {
                    self.read_form(waiting.form, &waiting.place, cx, &mut reading)?
                }
                _ => reading.waiting.push(waiting),
            }
            for waiting in reading.waiting.drain(..) {
                ends_with_nothing = matches!(waiting.kind, Kind::Nothing);
                if !ends_with_nothing {
                    body.push(self.desugar_waiting(waiting, cx)?);
                }
            }
        }
        if ends_with_nothing {
            body.push(CoreExpr::new(CoreExprKind::Literal(Lit::UNSPECIFIED)));
        }
        Ok(body)
    }

    /// Whether `forms`, a body's as they stand before it is read, could define
    /// something: one of them is a macro use, or a core form that defines or
    /// splices. It looks into a `begin`, and at so many forms and no more, since
    /// a `begin` can be circular. Of more than that it says that they could.
    pub(super) fn may_define<'gc>(&self, forms: &[Value<'gc>], cx: &FormCx<'_, 'gc>) -> bool {
        const LOOKED_AT: usize = 64;
        let mut to_look_at = forms.to_vec();
        for _ in 0..LOOKED_AT {
            let Some(form) = to_look_at.pop() else {
                return false;
            };
            if !form.is_pair() {
                continue;
            }
            let (head, args) = cx.get_pair(form);
            let head = self
                .identifier_of(head, cx)
                .and_then(|(name, scopes)| self.resolve_syntax(&name, &scopes, cx));
            match head {
                None => {}
                Some(SyntaxRef::CoreSyntax(CoreForm::Begin)) => {
                    match utils::list_to_vec_tagged(args, cx) {
                        Ok(parts) => to_look_at.extend(parts),
                        // Reading the body reports it.
                        Err(_) => return true,
                    }
                }
                Some(SyntaxRef::CoreSyntax(core)) if !defines_or_splices(core) => {}
                Some(_) => return true,
            }
        }
        true
    }

    fn read_forms<'gc>(
        &self,
        forms: &[Value<'gc>],
        place: &Place<'a>,
        cx: &mut FormCx<'_, 'gc>,
        reading: &mut Reading<'a, 'gc>,
    ) -> Result<()> {
        forms
            .iter()
            .try_for_each(|&form| self.read_form(form, place, cx, reading))
    }

    /// Read `form`, which stands at `place` in the body that `self` has entered,
    /// and add what it comes to to `reading`.
    fn read_form<'gc>(
        &self,
        form: Value<'gc>,
        place: &Place<'a>,
        cx: &mut FormCx<'_, 'gc>,
        reading: &mut Reading<'a, 'gc>,
    ) -> Result<()> {
        if !form.is_pair() {
            reading.waiting.push(Waiting {
                form,
                kind: Kind::Expression,
                place: place.clone(),
            });
            return Ok(());
        }
        // An expansion can lead to another one, and a `begin` hold another, to
        // the limit that every form is held to (#617).
        patina_core::walk::ensure_sufficient_stack(|| {
            let source = self.lookup_source(form, cx);
            self.within_form(form, cx, |cx| {
                self.read_open_form(form, source.as_ref(), place, cx, reading)
            })
            .map_err(|error| error.at_opt(source))
        })
    }

    /// [`Self::read_form`], for a pair that has been entered.
    fn read_open_form<'gc>(
        &self,
        form: Value<'gc>,
        source: Option<&SourceLocation>,
        place: &Place<'a>,
        cx: &mut FormCx<'_, 'gc>,
        reading: &mut Reading<'a, 'gc>,
    ) -> Result<()> {
        let here = place.desugarer(self);
        let (head, args) = cx.get_pair(form);
        let syntax = here
            .identifier_of(head, cx)
            .and_then(|(name, scopes)| here.resolve_syntax(&name, &scopes, cx));
        let before = reading.waiting.len();
        let kind = match syntax {
            Some(SyntaxRef::Macro(mac, compiled)) => {
                let expansion = here.expand_use(form, mac, &compiled, source, cx)?;
                let place = match source {
                    None => place.clone(),
                    Some(at) => Place {
                        inside: place.inside.clone(),
                        made_by: Some(Rc::new(MacroUse {
                            at: at.clone(),
                            name: compiled.name.clone(),
                        })),
                    },
                };
                return self.read_form(expansion, &place, cx, reading);
            }
            Some(SyntaxRef::CoreSyntax(core)) => match core {
                CoreForm::Define | CoreForm::DefineSyntax if reading.late => {
                    let use_at = place.made_by.as_ref().map(|made_by| made_by.at.clone());
                    return Err(DesugarError::InvalidSyntax(
                        "a macro that makes a definition has to be defined above its use"
                            .to_string(),
                    )
                    .at_opt(use_at));
                }
                CoreForm::Define => {
                    if let Some(name) = here.defined_once(args, cx, reading)? {
                        // As a variable of the body.
                        cx.define_with_scopes_in_frame(
                            NamespaceView::of(&here.env),
                            name.name.to_string(),
                            name.scopes,
                            Value::UNSPECIFIED,
                        );
                    }
                    Kind::Definition
                }
                CoreForm::DefineSyntax => {
                    here.defined_once(args, cx, reading)?;
                    here.desugar_define_syntax_tagged(args, cx)?;
                    Kind::Nothing
                }
                CoreForm::Begin => {
                    let parts = utils::list_to_vec_tagged(args, cx)?;
                    self.read_forms(&parts, place, cx, reading)?;
                    Kind::Nothing
                }
                CoreForm::CondExpand => {
                    let parts = here.cond_expand_clause(args, cx)?;
                    self.read_forms(&parts, place, cx, reading)?;
                    Kind::Nothing
                }
                CoreForm::Include | CoreForm::IncludeCi => {
                    let fold_case = core == CoreForm::IncludeCi;
                    for filename in Self::include_filenames(args, cx)? {
                        let (path, forms) = here.included_file(filename, cx, fold_case)?;
                        // A file is read with the paths in it standing beside
                        // it. What waits in it is desugared later, so it takes
                        // that along.
                        let place = match here.beside_file(&path) {
                            None => place.clone(),
                            Some(beside) => place.inside(beside),
                        };
                        self.read_forms(&forms, &place, cx, reading)?;
                    }
                    Kind::Nothing
                }
                CoreForm::SplicingLetSyntax | CoreForm::SplicingLetrecSyntax => {
                    let is_letrec = core == CoreForm::SplicingLetrecSyntax;
                    let (splice, parts) = here.prepare_local_syntax(args, cx, is_letrec, true)?;
                    self.read_forms(&parts, &place.inside(splice), cx, reading)?;
                    Kind::Nothing
                }
                _ => {
                    debug_assert!(!defines_or_splices(core), "{core:?} is no expression");
                    Kind::Expression
                }
            },
            None => Kind::Expression,
        };
        // The parts of a form that splices have taken its place, if it has any.
        if reading.waiting.len() == before {
            reading.waiting.push(Waiting {
                form,
                kind,
                place: place.clone(),
            });
        }
        Ok(())
    }

    /// Desugar a definition or an expression of the body that `self` has entered,
    /// now that the whole body has been read.
    fn desugar_waiting<'gc>(
        &self,
        waiting: Waiting<'a, 'gc>,
        cx: &mut FormCx<'_, 'gc>,
    ) -> Result<CoreExpr> {
        let Waiting { form, kind, place } = waiting;
        let here = place.desugarer(self);
        let desugared = match kind {
            // Not from its head on, which the body may have bound since.
            Kind::Definition => here.desugar_located(form, cx, |cx| {
                here.within_form(form, cx, |cx| {
                    let args = cx.cdr(form);
                    here.desugar_define_tagged(args, cx)
                })
            }),
            _ => here.desugar_expression(form, cx),
        };
        let Some(made_by) = &place.made_by else {
            return desugared;
        };
        let mut expr = desugared.map_err(|error| error.at_opt(Some(made_by.at.clone())))?;
        if expr.source.is_none() {
            let at = made_by.at.clone();
            expr.source = Some(expanded_at_use(at, &made_by.name, self.form.get()));
        }
        Ok(expr)
    }

    /// The name that `(define . args)` or `(define-syntax . args)` defines, and
    /// the scopes it is written with, if there is a name.
    pub(super) fn defined_name<'gc>(
        &self,
        args: Value<'gc>,
        cx: &FormCx<'_, 'gc>,
    ) -> Option<(Rc<str>, ScopeSet)> {
        let target = args.is_pair().then(|| cx.car(args))?;
        // `(define (name . formals) ...)`.
        let name = if target.is_pair() {
            cx.car(target)
        } else {
            target
        };
        self.identifier_of(name, cx)
    }

    /// The name that `(define . args)` or `(define-syntax . args)` defines in a
    /// body, as it is bound there. It is an error if the body has defined it
    /// before (#1629; decision 7 of `PRD/macro/SYNTAX_CASE_DESIGN.md`). R7RS
    /// 5.3.2 calls it an error, and Chez, Gauche, Racket and Guile refuse it.
    /// chibi takes the last one. A definition with no name in it is refused as
    /// it is desugared.
    fn defined_once<'gc>(
        &self,
        args: Value<'gc>,
        cx: &FormCx<'_, 'gc>,
        reading: &mut Reading<'a, 'gc>,
    ) -> Result<Option<IdentifierKey>> {
        let Some((name, as_written)) = self.defined_name(args, cx) else {
            return Ok(None);
        };
        let scopes = self.definition_scopes(as_written.clone());
        let key = IdentifierKey::new(name, scopes);
        if reading.defined.insert(key.clone()) {
            return Ok(Some(key));
        }
        let written = self.written_spelling(&key.name, &as_written);
        Err(DesugarError::InvalidSyntax(format!(
            "a body cannot define `{}` twice",
            written.as_ref().unwrap_or(&key.name)
        )))
    }
}
