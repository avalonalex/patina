//! The new expander (#1640, stage 1 of syntax-case): the walk through a
//! program's forms that expands its macros and decides what each name means, on
//! syntax objects. `PRD/macro/SYNTAX_CASE_DESIGN.md` is its design, and
//! `scripts/syntax_case/model.py` the model of it, from which the rules here
//! are taken.
//!
//! **It stands beside the one in use** (`crate::desugarer`), and takes its
//! place only in a process that is started with `PATINA_EXPANDER=walk`
//! ([`chosen`]). Both give the same code, [`CoreExpr`], so the backends do not
//! know which one ran. A process has one of the two for all it expands, since
//! they do not understand each other's macros.
//!
//! **It does not recurse.** What is left to do is a stack of [`Task`]s and what
//! has been made a stack of expressions, so it can stop between any two tasks
//! and go on later. Today one thing stops it, an `import` in the middle of a
//! form ([`Stop::Import`]), whose library has to be loaded and run first. A
//! transformer that is a procedure will be the next.
//!
//! | File | What it has |
//! |---|---|
//! | `names.rs` | What a name means, and how code names a variable |
//! | `place.rs` | Where a form stands |
//! | `body.rs` | The forms of a program, a library or a body: what they define, from left to right, before the rest is looked at |
//! | `library.rs` | The forms of a library while its code runs |
//! | `forms.rs` | Expressions, and the core forms |
//! | `quasi.rs` | `quasiquote` |

mod body;
mod forms;
pub(crate) mod library;
mod names;
mod place;
mod quasi;

use std::rc::Rc;
use std::sync::OnceLock;

use patina_core::scope_trace;
use patina_core::walk::MAX_FORM_DEPTH;
use patina_core::{
    CoreExpr, CoreExprKind, Formals, Home, Lit, QuasiTemplate, ScopeSet, SourceLocation, Syntax,
    Value,
};
use patina_macros::{MacroError, syntax_rules};
use patina_runtime::HasDiagnostic;

use crate::ImportSet;
use crate::desugarer::{DesugarError, Desugarer, FormCx, Result};
use body::{Scan, Waiting};
use names::{Meant, Names, Reference};
use place::{At, Form};

/// Whether this process expands with this expander: a switch for tests, and
/// for comparing the two. Any value but the two ends the process, as one of
/// `PATINA_JIT` does.
pub(crate) fn chosen() -> bool {
    static CHOSEN: OnceLock<bool> = OnceLock::new();
    *CHOSEN.get_or_init(|| match std::env::var("PATINA_EXPANDER").as_deref() {
        Err(_) | Ok("" | "desugarer") => false,
        Ok("walk") => true,
        other => panic!("PATINA_EXPANDER={other:?}: the values are `desugarer` and `walk`"),
    })
}

/// What an expression may contain.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stand {
    /// At the top level of a program, be it inside another: a definition too
    /// (#884).
    Loose,
    /// A form of a body that was no definition when the body was read, and may
    /// have become one since.
    Late,
    /// An operand, and the like.
    Operand,
}

impl Stand {
    fn inside(self) -> Self {
        match self {
            Stand::Loose => Stand::Loose,
            _ => Stand::Operand,
        }
    }
}

/// What is left to do.
enum Task<'gc> {
    /// A form at top level that the program wrote.
    Top(Form<'gc>),
    Expression(Form<'gc>, Stand),
    /// Read forms for what they define.
    Scan(Box<Scan<'gc>>),
    /// Expand what such a form left.
    Finish(Waiting<'gc>, Stand),
    /// Hand out what the forms of a library left.
    Keep(Vec<Waiting<'gc>>),
    /// Load the libraries of an `import`, the last of these first.
    Import(Vec<ImportSet>, Option<SourceLocation>),
    /// Make an expression of those that were made last. It is at the place of
    /// the form that it was made of.
    Build(Build, Option<SourceLocation>),
}

/// An expression whose parts are made first.
enum Build {
    /// Of so many, which is left out where it is one.
    Begin(usize),
    If,
    Set(Reference),
    Define(Rc<str>, ScopeSet),
    /// With so many operands.
    Call(usize),
    /// `apply`, with so many arguments.
    Apply(usize),
    /// With a body of so many.
    Lambda(Formals, usize),
    /// A body of so many that is no procedure's.
    Local(usize),
    /// A template, with so many expressions in it.
    Quasiquote(QuasiTemplate, usize),
}

/// Why the expander stopped.
enum Stop<'gc> {
    Done(CoreExpr),
    /// The forms of a library have been read, and these wait.
    Read(Vec<Waiting<'gc>>),
    /// It goes on once this has been imported into its namespace.
    Import(ImportSet),
}

struct Expander<'a, 'cx, 'gc> {
    /// What runs it, which knows the files, the imports, and what may be
    /// defined.
    outer: &'a Desugarer<'a>,
    cx: &'a mut FormCx<'cx, 'gc>,
    names: Names<'a, 'gc>,
    /// Where the forms stand that are around all others.
    outermost: Rc<At<'gc>>,
    tasks: Vec<Task<'gc>>,
    made: Vec<CoreExpr>,
}

/// Expand the top-level form `form`.
pub(crate) fn expand<'gc>(
    outer: &Desugarer<'_>,
    form: Value<'gc>,
    cx: &mut FormCx<'_, 'gc>,
) -> Result<CoreExpr> {
    let mut expander = Expander::new(outer, cx);
    let form = expander.written_form(form);
    expander.tasks.push(Task::Top(form));
    let Stop::Done(code) = drive(&mut expander)? else {
        unreachable!("only a library is handed out as it is read");
    };
    Ok(code)
}

/// Run `expander` to its end, and import what it stops for.
fn drive<'gc>(expander: &mut Expander<'_, '_, 'gc>) -> Result<Stop<'gc>> {
    loop {
        match expander.run()? {
            Stop::Import(set) => {
                let outer = expander.outer;
                let import = outer
                    .import_handler
                    .expect("it stops only where there is one");
                import(&set, outer.env(), expander.cx)?;
            }
            end => return Ok(end),
        }
    }
}

/// What a form is, once its head is not the name of a macro.
enum Head<'gc> {
    /// Nothing that has a head.
    Datum,
    Name(Meant<'gc>),
    Core(patina_core::CoreForm),
    /// A call, of what the name at its head means if it has one.
    Call(Option<Meant<'gc>>),
}

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(DesugarError::InvalidSyntax(message.into()))
}

impl<'a, 'cx, 'gc> Expander<'a, 'cx, 'gc> {
    fn new(outer: &'a Desugarer<'a>, cx: &'a mut FormCx<'cx, 'gc>) -> Self {
        let home = cx.mutable_specifier(outer.env());
        let text = cx.wrap_syntax(Value::NULL, Home::Namespace(home));
        Expander {
            outer,
            names: Names::new(outer, home),
            cx,
            outermost: Rc::new(At {
                text,
                step: None,
                file: None,
            }),
            tasks: Vec::new(),
            made: Vec::new(),
        }
    }
}

impl<'gc> Expander<'_, '_, 'gc> {
    fn run(&mut self) -> Result<Stop<'gc>> {
        let _phase = scope_trace::enter(scope_trace::Phase::Desugar);
        while let Some(task) = self.tasks.pop() {
            let done = match task {
                Task::Top(mut form) => {
                    let done = self.top(&mut form);
                    done.map_err(|error| self.blame(error, &form))
                }
                Task::Expression(mut form, stand) => {
                    let done = self.expression(&mut form, stand);
                    done.map_err(|error| self.blame(error, &form))
                }
                Task::Scan(scan) => self.scan(scan),
                Task::Finish(waiting, stand) => self.finish(waiting, stand),
                Task::Keep(waiting) => return Ok(Stop::Read(waiting)),
                Task::Import(mut sets, source) => match sets.pop() {
                    Some(set) => {
                        self.tasks.push(Task::Import(sets, source));
                        return Ok(Stop::Import(set));
                    }
                    None => Ok(()),
                },
                Task::Build(build, source) => {
                    self.build(build, source);
                    Ok(())
                }
            };
            if let Err(error) = done {
                return Err(self.blame_outer(error));
            }
        }
        debug_assert_eq!(self.made.len(), 1, "a form makes one expression");
        Ok(Stop::Done(self.made.pop().expect("what the form made")))
    }

    /// A form of the program's own text, which is in no other.
    fn written_form(&self, form: Value<'gc>) -> Form<'gc> {
        Form {
            syntax: self.cx.wrap_syntax_as(form, &self.outermost.text),
            at: Rc::clone(&self.outermost),
            depth: 0,
        }
    }

    /// `error`, which `form` gave, with its place.
    fn blame(&self, error: DesugarError, form: &Form<'gc>) -> DesugarError {
        match error.source_location() {
            Some(_) => error,
            None => error.at_opt(self.location(form)),
        }
    }

    /// `error` at the place of the innermost form around it that has one, where
    /// it has none yet.
    fn blame_outer(&self, error: DesugarError) -> DesugarError {
        if error.source_location().is_some() {
            return error;
        }
        let around = self.tasks.iter().rev().find_map(|task| match task {
            Task::Build(_, source) | Task::Import(_, source) => source.clone(),
            Task::Scan(scan) => scan.source.clone(),
            _ => None,
        });
        error.at_opt(around)
    }

    // ---- Macros.

    /// Expand `form` until its head is no macro's name. It is then what the
    /// last macro made.
    fn head(&mut self, form: &mut Form<'gc>) -> Result<Head<'gc>> {
        loop {
            let syntax = &form.syntax;
            let Some((first, _)) = self.cx.try_pair(syntax.datum()) else {
                return Ok(match self.cx.identifier_in(syntax) {
                    Some(_) => Head::Name(self.names.meaning(self.cx, syntax)),
                    None => Head::Datum,
                });
            };
            self.check(form)?;
            let first = self.cx.syntax_part(syntax, first);
            if self.cx.identifier_in(&first).is_none() {
                return Ok(Head::Call(None));
            }
            match self.names.meaning(self.cx, &first) {
                Meant::Core(core) => return Ok(Head::Core(core)),
                Meant::Macro(object) => *form = self.step(form, object)?,
                variable => return Ok(Head::Call(Some(variable))),
            }
        }
    }

    /// Refuse a form whose end comes back to its start, one that contains
    /// itself, and one that nests too deeply, or came out of too many steps.
    fn check(&self, form: &Form<'gc>) -> Result<()> {
        let datum = form.syntax.datum();
        if self.cx.spine_is_circular(datum) {
            return invalid(format!(
                "a form must be a proper list, not a circular one: {}",
                self.written(&form.syntax)
            ));
        }
        if form.depth + 1 < MAX_FORM_DEPTH {
            return Ok(());
        }
        // A level early, for it to be the form that says so and not the first
        // of its parts.
        if self.contains_itself(datum) {
            return invalid(format!(
                "a form cannot contain itself: {}",
                self.written(&form.syntax)
            ));
        }
        match form.depth < MAX_FORM_DEPTH {
            true => Ok(()),
            false => Err(self.too_deep(&form.syntax)),
        }
    }

    fn too_deep(&self, syntax: &Syntax<'gc>) -> DesugarError {
        DesugarError::nested_too_deeply(self.plain(syntax), self.cx)
    }

    /// Whether `datum` is a part of itself. Asked only once the walk has come
    /// far too deep.
    fn contains_itself(&self, datum: Value<'gc>) -> bool {
        let mut seen = std::collections::HashSet::new();
        let mut left = vec![datum];
        while let Some(next) = left.pop() {
            let inside = self.cx.syntax(next).map_or(next, |next| next.datum());
            let parts = match self.cx.try_pair(inside) {
                Some((car, cdr)) => vec![car, cdr],
                None if inside.is_vector() => self.cx.vector_elements(inside).to_vec(),
                None => continue,
            };
            for part in parts {
                if part == datum {
                    return true;
                }
                if seen.insert(part) {
                    left.push(part);
                }
            }
        }
        false
    }

    /// A use of the macro `object`: what it makes of `form`.
    fn step(&self, form: &Form<'gc>, object: Value<'gc>) -> Result<Form<'gc>> {
        let body = self.cx.get_macro(object).expect("a macro has a body");
        match syntax_rules::expand(self.cx, &self.names, object, &body, &form.syntax) {
            Ok((made, end)) => Ok(self.made_into(form, made, &body, end)),
            Err(MacroError::NoMatchingPattern(name)) => invalid(format!(
                "no `syntax-rules` pattern of `{name}` matches this use"
            )),
            Err(MacroError::NestedTooDeeply) => Err(self.too_deep(&form.syntax)),
            Err(other) => invalid(format!("Macro expansion failed: {other}")),
        }
    }

    // ---- What a form is made of.

    /// The first part of the list `syntax` and the list of the others.
    fn uncons(&self, syntax: &Syntax<'gc>) -> Option<(Syntax<'gc>, Syntax<'gc>)> {
        let (car, cdr) = self.cx.try_pair(syntax.datum())?;
        let part = |part| self.cx.syntax_part(syntax, part);
        Some((part(car), part(cdr)))
    }

    /// The parts of `syntax`, which has to be a proper list.
    fn list(&self, syntax: &Syntax<'gc>) -> Result<Vec<Syntax<'gc>>> {
        match self.cx.syntax_spine(syntax) {
            Some((parts, tail)) if tail.datum().is_null() => Ok(parts),
            Some((_, tail)) => Err(DesugarError::ExpectedProperList(format!(
                "got an improper list ending with {}",
                self.written(&tail)
            ))),
            None => Err(DesugarError::ExpectedProperList(format!(
                "got a circular list: {}",
                self.written(syntax)
            ))),
        }
    }

    /// The parts of `form` after its head.
    fn operands(&self, form: &Form<'gc>) -> Result<Vec<Syntax<'gc>>> {
        let (_, operands) = self.uncons(&form.syntax).expect("a form with a head");
        self.list(&operands)
    }

    /// `syntax` as quoted data. Two quotes of one datum in a form give one, but
    /// not in two definitions of a library, which are finished one by one.
    fn quoted(&mut self, syntax: &Syntax<'gc>) -> Value<'gc> {
        let FormCx { cx, quoted, .. } = self.cx;
        cx.strip_syntax(syntax.datum(), quoted)
    }

    // ---- What is made.

    fn push(&mut self, kind: CoreExprKind, source: Option<SourceLocation>) {
        let mut made = CoreExpr::new(kind);
        made.source = source;
        self.made.push(made);
    }

    fn push_unspecified(&mut self) {
        self.push(CoreExprKind::Literal(Lit::UNSPECIFIED), None);
    }

    /// The last expression that was made.
    fn last(&mut self) -> Rc<CoreExpr> {
        Rc::new(self.made.pop().expect("an expression for each part"))
    }

    fn last_of(&mut self, count: usize) -> Vec<CoreExpr> {
        self.made.split_off(self.made.len() - count)
    }

    fn build(&mut self, build: Build, source: Option<SourceLocation>) {
        let kind = match build {
            Build::Begin(1) => return,
            Build::Begin(count) => CoreExprKind::Begin(self.last_of(count)),
            Build::If => {
                let (else_, then, test) = (self.last(), self.last(), self.last());
                CoreExprKind::If { test, then, else_ }
            }
            Build::Set(Reference { name, scopes, link }) => {
                CoreExprKind::linked_set(name, scopes, self.last(), link)
            }
            Build::Define(name, scopes) => CoreExprKind::Define {
                name,
                scopes,
                value: self.last(),
            },
            Build::Call(count) => {
                let args = self.last_of(count);
                CoreExprKind::App {
                    func: self.last(),
                    args,
                }
            }
            Build::Apply(count) => {
                let args = self.last_of(count);
                CoreExprKind::Apply {
                    func: self.last(),
                    args,
                }
            }
            Build::Lambda(params, count) => CoreExprKind::Lambda {
                params,
                body: self.last_of(count),
                binding_scopes: Rc::default(),
            },
            Build::Local(count) => {
                let body = self.last_of(count);
                let defines = |made: &CoreExpr| matches!(made.kind, CoreExprKind::Define { .. });
                if !body.iter().any(defines) {
                    self.made.extend(body);
                    return self.build(Build::Begin(count), source);
                }
                CoreExprKind::App {
                    func: CoreExpr::rc(CoreExprKind::Lambda {
                        params: Formals::Fixed(Vec::new()),
                        body,
                        binding_scopes: Rc::default(),
                    }),
                    args: Vec::new(),
                }
            }
            Build::Quasiquote(mut template, count) => {
                quasi::fill(&mut template, &mut self.last_of(count).into_iter());
                CoreExprKind::Quasiquote(template)
            }
        };
        self.push(kind, source);
    }

    /// The `import` that `form` is: its sets, the last one first, for whoever
    /// runs the expander to import, and the code that is left of it. Without
    /// an import handler that code is the import.
    fn import(&mut self, form: &Form<'gc>) -> Result<(Vec<ImportSet>, CoreExpr)> {
        let (_, operands) = self.uncons(&form.syntax).expect("a form with a head");
        // As data: an import set is read by its words.
        let sets = self.list(&operands)?;
        let sets: Vec<_> = sets.iter().map(|set| self.quoted(set)).collect();
        if sets.is_empty() {
            return invalid("import requires at least one import set");
        }
        let source = self.location(form);
        let made = |kind| {
            let mut made = CoreExpr::new(kind);
            made.source = source;
            made
        };
        if self.outer.import_handler.is_none() {
            let import_sets = sets.into_iter().map(|set| self.cx.literals.add(set));
            let import_sets = import_sets.collect();
            return Ok((Vec::new(), made(CoreExprKind::Import { import_sets })));
        }
        let parse = |set| {
            crate::LibraryDefinition::parse_import_set_tagged(set, self.cx).map_err(|e| {
                DesugarError::InvalidSyntax(format!("Invalid import set: {e}"))
                    .with_diagnostic(e.diagnostic())
            })
        };
        let sets = sets.into_iter().rev().map(parse).collect::<Result<_>>()?;
        Ok((sets, made(CoreExprKind::Literal(Lit::UNSPECIFIED))))
    }
}
