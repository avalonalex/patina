//! The forms of a program, a library or a body (`SYNTAX_CASE_DESIGN.md`, "A
//! body" and "Libraries, programs and `eval`").
//!
//! They are read from left to right, each until its head is a core form
//! ([`Expander::scan`]). A definition binds its name then, and a keyword gets
//! its macro. What is left of them waits until all are read, since a later one
//! may define a name that an earlier one uses, and is finished in order
//! ([`Expander::finish`]).
//!
//! A form at top level that the program wrote goes part by part instead, where
//! it is a `begin` or the like ([`Expander::top`]): each part is finished
//! before the next is looked at.

use std::rc::Rc;

use patina_core::{
    CoreExpr, CoreExprKind, CoreForm, Filed, Formals, Lit, NamespaceView, Scope, ScopeId, ScopeSet,
    ScopedParam, SourceLocation, Syntax, Value,
};
use patina_macros::MacroError;
use patina_macros::syntax_rules::{self, Rules};

use super::names::trace_binder;
use super::place::{At, Form};
use super::{Build, Expander, Head, Meant, Stand, Task, invalid};
use crate::desugarer::{Definitions, DesugarError, Result};

/// Forms that are being read.
pub(super) struct Scan<'gc> {
    /// Those that are not read yet, the next one last.
    left: Vec<Form<'gc>>,
    waiting: Vec<Waiting<'gc>>,
    /// Whether what was made last is of this one, and waits with the others.
    made: bool,
    of: Of,
    pub(super) source: Option<SourceLocation>,
}

impl<'gc> Scan<'gc> {
    fn new(left: Vec<Form<'gc>>, of: Of, source: Option<SourceLocation>) -> Box<Self> {
        Box::new(Scan {
            left,
            waiting: Vec::new(),
            made: false,
            of,
            source,
        })
    }
}

/// What the forms are.
enum Of {
    /// At top level, where an `import` may stand if it is in no expression.
    Top { imports: bool },
    /// Those of a library.
    Library,
    /// The body of a procedure that has these parameters.
    Procedure(Formals),
    /// A body that is no procedure's.
    Local,
}

impl Of {
    fn is_body(&self) -> bool {
        matches!(self, Of::Procedure(_) | Of::Local)
    }

    /// Whether an `import` may stand among them.
    fn imports(&self) -> bool {
        matches!(self, Of::Top { imports: true } | Of::Library)
    }
}

/// What is left of a form that has been read.
pub(super) enum Waiting<'gc> {
    Expression(Form<'gc>),
    Definition(Definition<'gc>),
    /// The definition of a keyword, or a `begin` without parts.
    Nothing(Option<SourceLocation>),
    /// What an `import` leaves, or a `%begin-first`.
    Made(CoreExpr),
}

/// The definition of a variable, and how the code names that.
pub(super) struct Definition<'gc> {
    pub(super) form: Form<'gc>,
    pub(super) name: Rc<str>,
    pub(super) scopes: ScopeSet,
    value: Defined<'gc>,
}

/// The value of a definition.
enum Defined<'gc> {
    Expression(Syntax<'gc>),
    Procedure {
        formals: Syntax<'gc>,
        body: Syntax<'gc>,
    },
}

impl<'gc> Expander<'_, '_, 'gc> {
    // ---- At top level.

    /// A form at top level that the program wrote.
    pub(super) fn top(&mut self, form: &mut Form<'gc>) -> Result<()> {
        let first = self.uncons(&form.syntax).map(|(first, _)| first);
        let first = first.filter(|first| self.cx.identifier_in(first).is_some());
        let parts = match first.map(|first| self.names.meaning(self.cx, &first)) {
            Some(Meant::Core(core)) => {
                self.check(form)?;
                self.parts_in_place(core, form)?
            }
            _ => None,
        };
        let Some(parts) = parts else {
            return self.scan_whole(form, true);
        };
        if parts.is_empty() {
            self.push_unspecified();
            return Ok(());
        }
        let source = self.location(form);
        self.tasks
            .push(Task::Build(Build::Begin(parts.len()), source));
        self.tasks.extend(parts.into_iter().rev().map(Task::Top));
        Ok(())
    }

    /// The forms that take the place of `form` among those around it, if it is
    /// one of the core forms that do so.
    pub(super) fn parts_in_place(
        &mut self,
        core: CoreForm,
        form: &Form<'gc>,
    ) -> Result<Option<Vec<Form<'gc>>>> {
        Ok(Some(match core {
            CoreForm::Begin | CoreForm::BeginFirst => {
                let parts = self.operands(form)?;
                parts.into_iter().map(|part| form.part(part)).collect()
            }
            CoreForm::CondExpand => self.chosen_clause(form)?,
            CoreForm::Include => self.included(form, false)?,
            CoreForm::IncludeCi => self.included(form, true)?,
            CoreForm::SplicingLetSyntax | CoreForm::SplicingLetrecSyntax => {
                self.local_keywords(core, form, true)?
            }
            _ => return Ok(None),
        }))
    }

    /// Read all that `form` becomes before any of it is finished: what a macro
    /// made at top level, and a definition or a `begin` in an expression there.
    pub(super) fn scan_whole(&mut self, form: &Form<'gc>, imports: bool) -> Result<()> {
        self.scan(Scan::new(vec![form.clone()], Of::Top { imports }, None))
    }

    /// To read `form` of a library.
    pub(super) fn library_scan(&self, form: Form<'gc>) -> Task<'gc> {
        Task::Scan(Scan::new(vec![form], Of::Library, None))
    }

    // ---- Reading.

    /// Read what is left of `scan`, and then have it finished.
    pub(super) fn scan(&mut self, mut scan: Box<Scan<'gc>>) -> Result<()> {
        if std::mem::take(&mut scan.made) {
            let made = self.made.pop().expect("what it waited for");
            scan.waiting.push(Waiting::Made(made));
        }
        while let Some(mut form) = scan.left.pop() {
            let read = self.read(&mut form, &mut scan);
            let read = read.map_err(|error| self.blame(error, &form));
            // The scan is not among the tasks now, so its place is asked for
            // here.
            let first = read.map_err(|error| match error.source_location() {
                Some(_) => error,
                None => error.at_opt(scan.source.clone()),
            })?;
            if let Some(first) = first {
                self.tasks.push(Task::Scan(scan));
                self.tasks.push(first);
                return Ok(());
            }
        }
        self.finish_all(*scan);
        Ok(())
    }

    /// Read one form. What is to be done before the next one is read, if there
    /// is anything: the libraries of an `import` are loaded, and the forms of a
    /// `%begin-first` expanded.
    fn read(&mut self, form: &mut Form<'gc>, scan: &mut Scan<'gc>) -> Result<Option<Task<'gc>>> {
        let Head::Core(core) = self.head(form)? else {
            scan.waiting.push(Waiting::Expression(form.clone()));
            return Ok(None);
        };
        match core {
            CoreForm::Define => {
                self.may_define(form, &scan.of)?;
                let definition = self.definition(form, scan.of.is_body())?;
                scan.waiting.push(Waiting::Definition(definition));
            }
            CoreForm::DefineSyntax => {
                self.may_define(form, &scan.of)?;
                self.keyword_definition(form, scan.of.is_body())?;
                let source = self.location(form);
                scan.waiting.push(Waiting::Nothing(source));
            }
            // In an expression it is one, with a body of its own.
            CoreForm::SplicingLetSyntax | CoreForm::SplicingLetrecSyntax
                if matches!(scan.of, Of::Top { imports: false }) =>
            {
                scan.waiting.push(Waiting::Expression(form.clone()));
            }
            CoreForm::Import if scan.of.imports() => {
                if self.outer.definitions == Definitions::Nowhere {
                    return Err(DesugarError::ImmutableEnvironment("cannot import".into()));
                }
                let (sets, made) = self.import(form)?;
                scan.waiting.push(Waiting::Made(made));
                let source = scan.source.clone();
                return Ok((!sets.is_empty()).then(|| Task::Import(sets, source)));
            }
            CoreForm::BeginFirst if let Of::Top { imports } = scan.of => {
                let parts = self.parts_in_place(core, form)?;
                let mut left = parts.expect("they take its place");
                left.reverse();
                scan.made = true;
                let first = Scan::new(left, Of::Top { imports }, self.location(form));
                return Ok(Some(Task::Scan(first)));
            }
            core => match self.parts_in_place(core, form)? {
                None => scan.waiting.push(Waiting::Expression(form.clone())),
                Some(parts) if parts.is_empty() => {
                    let source = self.location(form);
                    scan.waiting.push(Waiting::Nothing(source));
                }
                Some(parts) => scan.left.extend(parts.into_iter().rev()),
            },
        }
        Ok(None)
    }

    /// Have what waits finished, and made into one expression.
    fn finish_all(&mut self, scan: Scan<'gc>) {
        let Scan {
            mut waiting,
            of,
            source,
            ..
        } = scan;
        let stand = match (&of, self.outer.definitions) {
            (Of::Top { .. }, Definitions::AsForms) => Stand::Operand,
            (Of::Top { .. }, _) => Stand::Loose,
            _ => Stand::Late,
        };
        if let Of::Library = of {
            self.tasks.push(Task::Keep(waiting));
            return;
        }
        if of.is_body() {
            // What is nothing to run counts only at the end, where it is the
            // value of the body.
            let last = waiting.pop();
            waiting.retain(|waiting| !matches!(waiting, Waiting::Nothing(_)));
            waiting.extend(last);
        }
        let count = waiting.len();
        let build = match of {
            Of::Top { .. } | Of::Library => Build::Begin(count),
            Of::Procedure(formals) => Build::Lambda(formals, count),
            Of::Local => Build::Local(count),
        };
        self.tasks.push(Task::Build(build, source));
        let tasks = waiting.into_iter().rev();
        self.tasks
            .extend(tasks.map(|waiting| Task::Finish(waiting, stand)));
    }

    pub(super) fn finish(&mut self, waiting: Waiting<'gc>, stand: Stand) -> Result<()> {
        match waiting {
            Waiting::Nothing(source) => {
                self.push(CoreExprKind::Literal(Lit::UNSPECIFIED), source);
                Ok(())
            }
            Waiting::Made(made) => {
                self.made.push(made);
                Ok(())
            }
            Waiting::Expression(form) => {
                self.tasks.push(Task::Expression(form, stand));
                Ok(())
            }
            Waiting::Definition(Definition {
                form,
                name,
                scopes,
                value,
            }) => {
                let source = self.location(&form);
                (self.tasks).push(Task::Build(Build::Define(name, scopes), source));
                match value {
                    Defined::Expression(value) => {
                        let value = form.part(value);
                        self.tasks.push(Task::Expression(value, stand.inside()));
                        Ok(())
                    }
                    Defined::Procedure { formals, body } => {
                        let made = self.procedure(&form, &formals, &body, None);
                        made.map_err(|error| self.blame(error, &form))
                    }
                }
            }
        }
    }

    // ---- Definitions.

    /// Refuse a definition in a namespace that may not be changed.
    fn may_define(&self, form: &Form<'gc>, of: &Of) -> Result<()> {
        if of.is_body() || self.outer.definitions != Definitions::Nowhere {
            return Ok(());
        }
        let what = self.what_it_defines(form);
        Err(DesugarError::ImmutableEnvironment(format!(
            "cannot define {what}"
        )))
    }

    /// The name that the definition `form` defines, for an error.
    pub(super) fn what_it_defines(&self, form: &Form<'gc>) -> String {
        let (_, operands) = self.uncons(&form.syntax).expect("a form with a head");
        let target = self.uncons(&operands).map(|(target, _)| target);
        let target = target.map(|target| match self.uncons(&target) {
            Some((name, _)) => name,
            None => target,
        });
        match target.and_then(|target| self.cx.identifier_in(&target)) {
            Some(name) => format!("`{name}`"),
            None => "anything".to_string(),
        }
    }

    /// Bind the name of the `define` that `form` is.
    fn definition(&mut self, form: &Form<'gc>, in_body: bool) -> Result<Definition<'gc>> {
        let (id, value) = self.parts_of_define(form)?;
        let (name, scopes) = self.define_variable(&id, in_body)?;
        Ok(Definition {
            form: form.clone(),
            name,
            scopes,
            value,
        })
    }

    /// The definition that `form` is, whose name was bound at top level when it
    /// was read.
    pub(super) fn defined(&self, form: Form<'gc>) -> Result<Definition<'gc>> {
        let (id, value) = self.parts_of_define(&form)?;
        Ok(Definition {
            name: self.cx.identifier_in(&id).expect("an identifier").into(),
            scopes: self.cx.marks_of(&id),
            form,
            value,
        })
    }

    /// Whether the name of `definition`, which a macro introduced, is still a
    /// variable after all that was read.
    pub(super) fn still_introduces(&self, definition: &Definition<'gc>) -> bool {
        let parts = self.parts_of_define(&definition.form);
        parts.is_ok_and(|(id, _)| self.names.is_introduced_variable(self.cx, &id))
    }

    /// The name that the `define` that `form` is defines, and its value.
    fn parts_of_define(&self, form: &Form<'gc>) -> Result<(Syntax<'gc>, Defined<'gc>)> {
        let (_, operands) = self.uncons(&form.syntax).expect("a form with a head");
        let parts = self.list(&operands)?;
        let Some((target, body)) = self.uncons(&operands) else {
            return invalid("define requires at least a name");
        };
        if let Some((id, formals)) = self.uncons(&target) {
            if self.cx.identifier_in(&id).is_none() {
                return invalid("define function name must be a symbol");
            }
            if parts.len() == 1 {
                return Err(DesugarError::EmptyBody("define".to_string()));
            }
            Ok((id, Defined::Procedure { formals, body }))
        } else {
            if self.cx.identifier_in(&target).is_none() {
                return invalid("define requires a symbol as first argument");
            }
            let [_, value] = parts[..] else {
                return Err(wrong_count("define", "2", parts.len()));
            };
            Ok((target, Defined::Expression(value)))
        }
    }

    /// Bind `id` to a variable: how the code names the definition.
    fn define_variable(&mut self, id: &Syntax<'gc>, in_body: bool) -> Result<(Rc<str>, ScopeSet)> {
        let name: Rc<str> = self.cx.identifier_in(id).expect("an identifier").into();
        if in_body {
            let number = ScopeId::fresh();
            self.file_once(id, number)?;
            let scopes = ScopeSet::singleton(number);
            trace_binder(self.cx, id, &scopes);
            return Ok((name, scopes));
        }
        let marks = self.cx.marks_of(id);
        if marks.is_empty() {
            let mut declarations = self.outer.declarations.borrow_mut();
            declarations.declare_name(Rc::clone(&name));
        } else {
            // One that a macro introduced is private to its step.
            self.names.introduce(self.cx, id, None);
        }
        Ok((name, marks))
    }

    /// File a definition in a body, which defines each name once (#1629).
    fn file_once(&mut self, id: &Syntax<'gc>, number: ScopeId) -> Result<()> {
        match self.cx.file_binder(id, true, number_of(number)) {
            Filed::New => Ok(()),
            Filed::Over(_) => invalid(format!("a body cannot define `{}` twice", self.written(id))),
            Filed::Namespace => unreachable!("the forms of a body have its rib"),
        }
    }

    /// The `define-syntax` that `form` is.
    fn keyword_definition(&mut self, form: &Form<'gc>, in_body: bool) -> Result<()> {
        let parts = self.operands(form)?;
        let (id, transformer) = match parts[..] {
            [id, transformer] if self.cx.identifier_in(&id).is_some() => (id, transformer),
            _ => return invalid("define-syntax requires (define-syntax name transformer)"),
        };
        let transformer = form.part(transformer);
        let name = self.cx.identifier_in(&id).expect("just looked at");
        // While its transformer is made, the name is a variable.
        if in_body {
            self.file_once(&id, ScopeId::fresh())?;
            let object = self.transformer(&transformer, name)?;
            self.cx.file_binder(&id, true, object);
            trace_binder(self.cx, &id, &self.cx.marks_of(&id));
        } else if self.cx.made_by(&id).is_some() {
            self.names.introduce(self.cx, &id, None);
            let object = self.transformer(&transformer, name)?;
            self.names.introduce(self.cx, &id, Some(object));
        } else {
            let declarations = &self.outer.declarations;
            declarations.borrow_mut().declare_name(name.into());
            let object = self.transformer(&transformer, name)?;
            declarations.borrow_mut().forget_name(name);
            self.cx
                .define(NamespaceView::of(self.outer.env()), name, object);
        }
        Ok(())
    }

    /// Bind the keywords of `form`, a `let-syntax` or one of its like: the
    /// forms of its body. Those of a splicing form may be none where they are
    /// `spliced` into what is around them.
    pub(super) fn local_keywords(
        &mut self,
        core: CoreForm,
        form: &Form<'gc>,
        spliced: bool,
    ) -> Result<Vec<Form<'gc>>> {
        let recursive = matches!(
            core,
            CoreForm::LetrecSyntax | CoreForm::SplicingLetrecSyntax
        );
        let parts = self.operands(form)?;
        let bindings = match parts.split_first() {
            Some((bindings, body)) if spliced || !body.is_empty() => bindings,
            _ => {
                return invalid(format!(
                    "{core} requires {}",
                    match spliced {
                        true => "a binding list",
                        false => "bindings and at least one body expression",
                    }
                ));
            }
        };
        let rib = Scope::splicing_rib();
        let mut keywords = Vec::new();
        for binding in self.list(bindings)? {
            let [id, transformer] = self.list(&binding)?[..] else {
                return invalid("Each let-syntax binding must be (name transformer)");
            };
            if self.cx.identifier_in(&id).is_none() {
                return invalid("Macro name must be a symbol");
            }
            let id = self.cx.with_scope(&id, rib);
            let inside = match recursive {
                true => self.cx.with_scope(&transformer, rib),
                false => transformer,
            };
            keywords.push((id, form.part(inside), None));
        }
        if !recursive {
            for (id, transformer, object) in &mut keywords {
                let name = self.cx.identifier_in(id).expect("just looked at");
                *object = Some(self.transformer(transformer, name)?);
            }
        }
        for (id, ..) in &keywords {
            let filed = (self.cx).file_binder(id, false, number_of(ScopeId::fresh()));
            if matches!(filed, Filed::Over(_)) {
                return invalid(format!(
                    "one form cannot bind the keyword `{}` twice",
                    self.written(id)
                ));
            }
        }
        for (id, transformer, object) in &keywords {
            let name = self.cx.identifier_in(id).expect("just looked at");
            let object = match object {
                Some(object) => *object,
                None => self.transformer(transformer, name)?,
            };
            self.cx.file_binder(id, false, object);
            trace_binder(self.cx, id, &self.cx.marks_of(id));
        }
        let at = Rc::new(At {
            text: self.cx.with_scope(&form.at.text, rib),
            step: form.at.step.clone(),
            file: form.at.file.clone(),
        });
        let body = parts[1..].iter().map(|part| Form {
            at: Rc::clone(&at),
            ..form.part(self.cx.with_scope(part, rib))
        });
        Ok(body.collect())
    }

    /// The macro that `form` describes, a `syntax-rules` form, for the keyword
    /// `name`.
    fn transformer(&mut self, form: &Form<'gc>, name: &str) -> Result<Value<'gc>> {
        let made = self.transformer_of(form, name);
        made.map_err(|error| self.blame(error, form))
    }

    fn transformer_of(&mut self, form: &Form<'gc>, name: &str) -> Result<Value<'gc>> {
        let parts = self.list(&form.syntax)?;
        let head = parts
            .first()
            .and_then(|head| Some((head, self.cx.identifier_in(head)?)));
        let Some((head, spelling)) = head else {
            return invalid("expected a `syntax-rules` transformer");
        };
        if !matches!(
            self.names.meaning(self.cx, head),
            Meant::Core(CoreForm::SyntaxRules)
        ) {
            return invalid(format!(
                "expected a `syntax-rules` transformer, but `{spelling}` is not bound to that \
                 keyword here"
            ));
        }
        let (ellipsis, literals, rules) = match &parts[1..] {
            [] => return invalid("syntax-rules requires literals and rules"),
            [ellipsis, rest @ ..] if self.cx.identifier_in(ellipsis).is_some() => match rest {
                [literals, rules @ ..] => (Some(*ellipsis), literals, rules),
                [] => {
                    return invalid(
                        "syntax-rules with custom ellipsis requires literals and rules",
                    );
                }
            },
            [literals, rules @ ..] => (None, literals, rules),
        };
        if ellipsis.is_none() && !literals.datum().is_null() && !literals.datum().is_pair() {
            return invalid("syntax-rules: expected literals list or ellipsis identifier");
        }
        let literals = self.list(literals)?;
        if literals.iter().any(|x| self.cx.identifier_in(x).is_none()) {
            return invalid("syntax-rules literals must be symbols");
        }
        let rule = |rule: &Syntax<'gc>| match self.list(rule)?[..] {
            [pattern, template] => Ok((pattern, template)),
            _ => invalid(format!(
                "Each syntax-rules rule must have exactly 2 elements (pattern template), in macro \
                 {name}"
            )),
        };
        let rules: Vec<_> = rules.iter().map(rule).collect::<Result<_>>()?;
        let first = rules.first().map(|(_, template)| form.part(*template));
        let rules = Rules {
            ellipsis,
            literals,
            rules,
            written_by: first.and_then(|template| self.chain_to_keep(&template)),
        };
        let made = syntax_rules::compile(self.cx, &self.names, name, &rules);
        made.map_err(|error| match error {
            MacroError::NestedTooDeeply => self.too_deep(&form.syntax),
            error => {
                DesugarError::InvalidSyntax(format!("Failed to compile macro {name}: {error}"))
            }
        })
    }

    // ---- Bodies.

    /// A procedure with the parameters `formals`, whose body is the list
    /// `body` of `form`'s parts.
    pub(super) fn procedure(
        &mut self,
        form: &Form<'gc>,
        formals: &Syntax<'gc>,
        body: &Syntax<'gc>,
        source: Option<SourceLocation>,
    ) -> Result<()> {
        let rib = Scope::rib();
        let formals = self.parameters(&self.cx.with_scope(formals, rib))?;
        let body = self.cx.with_scope(body, rib);
        let text = self.cx.with_scope(&form.at.text, rib);
        self.body(form, &body, &text, Of::Procedure(formals), source)
    }

    /// A body of `form` that is no procedure's: that of a `let-syntax`.
    pub(super) fn local_body(
        &mut self,
        parts: Vec<Form<'gc>>,
        source: Option<SourceLocation>,
    ) -> Result<()> {
        let rib = Scope::rib();
        let at = Rc::new(At {
            text: self.cx.with_scope(&parts[0].at.text, rib),
            step: parts[0].at.step.clone(),
            file: parts[0].at.file.clone(),
        });
        let left = parts.into_iter().rev().map(|part| Form {
            syntax: self.cx.with_scope(&part.syntax, rib),
            at: Rc::clone(&at),
            depth: part.depth,
        });
        let left = left.collect();
        self.scan(Scan::new(left, Of::Local, source))
    }

    /// The body that the list `body` is. Its rib goes on the whole list, and
    /// so costs the same however long that is.
    fn body(
        &mut self,
        form: &Form<'gc>,
        body: &Syntax<'gc>,
        text: &Syntax<'gc>,
        of: Of,
        source: Option<SourceLocation>,
    ) -> Result<()> {
        let rib = Scope::rib();
        let at = Rc::new(At {
            text: self.cx.with_scope(text, rib),
            step: form.at.step.clone(),
            file: form.at.file.clone(),
        });
        let parts = self.list(&self.cx.with_scope(body, rib))?;
        let left = parts.into_iter().rev().map(|syntax| Form {
            syntax,
            at: Rc::clone(&at),
            depth: form.depth + 1,
        });
        self.scan(Scan::new(left.collect(), of, source))
    }

    /// Bind the parameters `formals`, which have the rib of their procedure.
    fn parameters(&mut self, formals: &Syntax<'gc>) -> Result<Formals> {
        let refuse = |message| Err(DesugarError::InvalidFormals(message));
        let Some((fixed, rest)) = self.cx.syntax_spine(formals) else {
            return refuse(format!(
                "a parameter list cannot be circular: {}",
                self.written(formals)
            ));
        };
        let what = |x: &Syntax<'gc>| self.written(x);
        if let Some(x) = fixed.iter().find(|x| self.cx.identifier_in(x).is_none()) {
            return refuse(format!("Parameter must be a symbol, got {}", what(x)));
        }
        let has_rest = !rest.datum().is_null();
        if has_rest && self.cx.identifier_in(&rest).is_none() {
            return refuse(match fixed.is_empty() {
                true => format!(
                    "expected a symbol or a list of symbols, got {}",
                    what(&rest)
                ),
                false => format!("a rest parameter must be a symbol, got {}", what(&rest)),
            });
        }
        let parameter = |x: &Syntax<'gc>| {
            let name = self.cx.identifier_in(x).expect("just looked at");
            let number = ScopeId::fresh();
            match self.cx.file_binder(x, false, number_of(number)) {
                Filed::New => {
                    let scopes = ScopeSet::singleton(number);
                    trace_binder(self.cx, x, &scopes);
                    Ok(ScopedParam::with_scopes(name.into(), scopes))
                }
                _ => Err(DesugarError::DuplicateParameter {
                    name: name.to_string(),
                    context: "lambda".to_string(),
                }),
            }
        };
        let parameters = fixed.iter().map(parameter).collect::<Result<Vec<_>>>()?;
        Ok(match (has_rest, parameters.is_empty()) {
            (false, _) => Formals::Fixed(parameters),
            (true, true) => Formals::Variadic(parameter(&rest)?),
            (true, false) => Formals::Mixed {
                fixed: parameters,
                rest: parameter(&rest)?,
            },
        })
    }
}

/// What a binder is filed for that stands for the local variable `number`.
fn number_of<'gc>(number: ScopeId) -> Value<'gc> {
    Value::fixnum(number.as_usize() as i64)
}

pub(super) fn wrong_count(form: &str, expected: &str, got: usize) -> DesugarError {
    DesugarError::WrongArgCount {
        form: form.to_string(),
        expected: expected.to_string(),
        got,
    }
}
