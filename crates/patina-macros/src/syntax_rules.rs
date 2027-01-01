//! `syntax-rules` over syntax objects (#1640, stage 1 of syntax-case): what
//! the new expander compiles a macro's rules with, and runs them.
//!
//! The compiled rules are those of today's engine, [`Pattern`] and
//! [`Template`]. What they name as literals are syntax objects here: a literal
//! of a pattern to compare an identifier with, and a part of a template that
//! no pattern variable stands in, however large, as one. An object has the
//! scopes and the home of the place that it was written in, so a macro keeps
//! no environment and no scope set beside its rules.
//!
//! One use of a macro is one step (`PRD/macro/SYNTAX_CASE_DESIGN.md`, "Scopes,
//! marks and ribs"): its start goes on the whole use and its end on the whole
//! result ([`expand`]). So what the macro put into the result has the end as
//! its newest mark, and what came from the use has neither.
//!
//! Who an identifier means is the expander's to say ([`Meanings`]), since it
//! knows what the form around it has defined so far.

use std::collections::HashMap;
use std::rc::Rc;

use patina_core::source_document::ExpansionChain;
use patina_core::walk::{MAX_FORM_DEPTH, OpenNodes, ensure_sufficient_stack_if};
use patina_core::{
    CompiledMacro, CompiledRule, CoreForm, Cx, Home, LiteralId, PVRef, Pattern, Scope, ScopeSet,
    Syntax, Template, Value,
};

use crate::error::MacroError;
use crate::macro_expander::ExpandError;
use crate::macro_expander::utils::collect_template_vars_at_level;
use crate::macro_expander::validator::validate_rule;

/// What identifiers mean where the expander is.
pub trait Meanings<'gc> {
    /// The core form that `id` is bound to, if it is bound to one.
    fn core_form(&self, cx: &Cx<'gc>, id: &Syntax<'gc>) -> Option<CoreForm>;

    /// `free-identifier=?`.
    fn same_binding(&self, cx: &Cx<'gc>, a: &Syntax<'gc>, b: &Syntax<'gc>) -> bool;
}

type Result<T> = std::result::Result<T, MacroError>;

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(MacroError::InvalidSyntax(message.into()))
}

/// `syntax` as data, for a message.
fn written<'gc>(cx: &Cx<'gc>, syntax: &Syntax<'gc>) -> String {
    cx.format(cx.strip_syntax(syntax.datum(), &mut HashMap::new()))
}

// ---- Compiling.

/// The rules of a macro as they are written: `(syntax-rules ellipsis? literals
/// (pattern template) ...)`, taken apart.
pub struct Rules<'gc> {
    /// The ellipsis that the macro chose, if it chose one.
    pub ellipsis: Option<Syntax<'gc>>,
    pub literals: Vec<Syntax<'gc>>,
    pub rules: Vec<(Syntax<'gc>, Syntax<'gc>)>,
    /// The macros that made them, if they are in no program's own text.
    pub written_by: Option<ExpansionChain>,
}

/// Compile `rules` as the macro `name`: its object.
pub fn compile<'gc>(
    cx: &Cx<'gc>,
    meanings: &dyn Meanings<'gc>,
    name: &str,
    rules: &Rules<'gc>,
) -> Result<Value<'gc>> {
    let mut compiler = Compiler {
        cx,
        meanings,
        literals: &rules.literals,
        ellipsis: rules.ellipsis.as_ref(),
        escaped: false,
        variables: Vec::new(),
        max_level: 0,
        held: Vec::new(),
        open: OpenNodes::default(),
    };
    let compiled = (rules.rules.iter())
        .map(|(pattern, template)| compiler.rule(pattern, template))
        .collect::<Result<Vec<_>>>()?;
    let body = CompiledMacro {
        name: name.into(),
        written_by: rules.written_by.clone(),
        max_pvars: compiled
            .iter()
            .map(|rule| rule.num_pvars)
            .max()
            .unwrap_or(0),
        rules: compiled,
        definition_scopes: ScopeSet::new(),
        template_symbols: Default::default(),
        inherited_identifiers: HashMap::new(),
        definition_env: None,
        foreign_expansions: Vec::new(),
    };
    Ok(cx.alloc_macro(Rc::new(body), compiler.held))
}

struct Compiler<'a, 'gc> {
    cx: &'a Cx<'gc>,
    meanings: &'a dyn Meanings<'gc>,
    literals: &'a [Syntax<'gc>],
    ellipsis: Option<&'a Syntax<'gc>>,
    /// Whether a template is being read behind an `(... template)`.
    escaped: bool,
    /// The pattern variables of the rule, each at its index.
    variables: Vec<(Syntax<'gc>, PVRef)>,
    max_level: usize,
    /// What the macro object will hold.
    held: Vec<Value<'gc>>,
    open: OpenNodes,
}

/// A part of a template as it was read: without a pattern variable, or an
/// escape, in it, it stays what was written.
enum Part<'gc> {
    Constant(Syntax<'gc>),
    Filled(Template),
}

impl<'gc> Compiler<'_, 'gc> {
    fn rule(&mut self, pattern: &Syntax<'gc>, template: &Syntax<'gc>) -> Result<CompiledRule> {
        self.variables.clear();
        self.max_level = 0;
        let pattern = self.rule_pattern(pattern)?;
        let template = self.template(template, 0)?;
        let template = self.made(template);
        let cx = self.cx;
        let named = |(id, variable): &(Syntax<'gc>, PVRef)| {
            (*variable, Rc::from(cx.identifier_in(id).unwrap_or("?")))
        };
        let pvar_names: HashMap<PVRef, Rc<str>> = self.variables.iter().map(named).collect();
        if let Err(error) = validate_rule(&pattern, &template, &pvar_names) {
            return invalid(format!("validation failed: {error}"));
        }
        Ok(CompiledRule {
            pattern,
            template,
            num_pvars: self.variables.len(),
            max_level: self.max_level,
            pvar_names,
        })
    }

    fn hold(&mut self, value: Value<'gc>) -> LiteralId {
        self.held.push(value);
        LiteralId::new(self.held.len() - 1)
    }

    fn is_ellipsis(&self, x: &Syntax<'gc>) -> bool {
        let Some(name) = self.cx.identifier_in(x) else {
            return false;
        };
        let found = !self.escaped
            && match self.ellipsis {
                Some(chosen) => {
                    self.cx.identifier_in(chosen) == Some(name)
                        && self.cx.bound_identifiers_equal(chosen, x)
                }
                None => self.meanings.core_form(self.cx, x) == Some(CoreForm::Ellipsis),
            };
        found && !self.is_literal(x)
    }

    fn is_literal(&self, x: &Syntax<'gc>) -> bool {
        let mut literals = self.literals.iter();
        literals.any(|literal| self.cx.bound_identifiers_equal(literal, x))
    }

    /// `read`, for the pair or vector `x`, inside the ones that are open. A
    /// datum label can put one into itself (#459).
    fn within<T>(
        &mut self,
        x: &Syntax<'gc>,
        what: &str,
        read: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let compound = x.datum().is_pair() || x.datum().is_vector();
        if compound && self.open.depth() >= MAX_FORM_DEPTH {
            return Err(MacroError::NestedTooDeeply);
        }
        if compound && !self.open.enter(x.datum().tagged()) {
            let x = written(self.cx, x);
            return invalid(format!("a syntax-rules {what} cannot contain itself: {x}"));
        }
        let done = ensure_sufficient_stack_if(compound, || read(self));
        if compound {
            self.open.leave();
        }
        done
    }

    fn spine(&self, x: &Syntax<'gc>) -> Result<(Vec<Syntax<'gc>>, Syntax<'gc>)> {
        self.cx.syntax_spine(x).ok_or_else(|| {
            let x = written(self.cx, x);
            MacroError::InvalidSyntax(format!(
                "a syntax-rules pattern or template cannot be a circular list: {x}"
            ))
        })
    }

    /// The elements of the vector `x`.
    fn elements(&self, x: &Syntax<'gc>) -> Vec<Syntax<'gc>> {
        let elements = self.cx.vector_elements(x.datum());
        elements.iter().map(|y| self.cx.syntax_part(x, y)).collect()
    }

    // -- Patterns.

    /// The pattern of a rule. Its first element stands for the macro's name
    /// and matches anything (R7RS 4.3.2), and has to be an identifier (#1627).
    fn rule_pattern(&mut self, x: &Syntax<'gc>) -> Result<Pattern> {
        let (elements, tail) = self.spine(x)?;
        let Some((first, rest)) = elements.split_first() else {
            return invalid("Pattern must be a list starting with macro keyword");
        };
        if self.cx.identifier_in(first).is_none() {
            return invalid(format!(
                "the pattern of a syntax-rules rule has to begin with an identifier: {}",
                written(self.cx, x)
            ));
        }
        self.within(x, "pattern", |this| {
            let mut patterns = vec![Pattern::Wildcard];
            this.patterns(rest, 0, &mut patterns)?;
            this.ended(patterns, &tail, 0)
        })
    }

    fn pattern(&mut self, x: &Syntax<'gc>, level: usize) -> Result<Pattern> {
        self.within(x, "pattern", |this| this.open_pattern(x, level))
    }

    fn open_pattern(&mut self, x: &Syntax<'gc>, level: usize) -> Result<Pattern> {
        let datum = x.datum();
        if self.cx.identifier_in(x).is_some() {
            if self.is_literal(x) {
                let literal = self.cx.alloc_syntax(x);
                return Ok(Pattern::Literal(self.hold(literal)));
            }
            // One that follows a pattern was read with it.
            if self.is_ellipsis(x) {
                return invalid(format!(
                    "an ellipsis has to follow a pattern in a syntax-rules pattern: {}",
                    written(self.cx, x)
                ));
            }
            return match self.meanings.core_form(self.cx, x) {
                Some(CoreForm::Underscore) => Ok(Pattern::Wildcard),
                _ => self.variable(x, level).map(Pattern::Var),
            };
        }
        if datum.is_pair() {
            let (elements, tail) = self.spine(x)?;
            let mut patterns = Vec::with_capacity(elements.len());
            self.patterns(&elements, level, &mut patterns)?;
            return self.ended(patterns, &tail, level);
        }
        if datum.is_vector() {
            let elements = self.elements(x);
            let mut patterns = Vec::with_capacity(elements.len());
            self.patterns(&elements, level, &mut patterns)?;
            return Ok(Pattern::Vector(patterns));
        }
        Ok(match datum.is_null() {
            true => Pattern::List(Vec::new()),
            false => Pattern::Literal(self.hold(datum)),
        })
    }

    /// The pattern of a list whose elements are `patterns` and whose end is
    /// `tail`.
    fn ended(
        &mut self,
        patterns: Vec<Pattern>,
        tail: &Syntax<'gc>,
        level: usize,
    ) -> Result<Pattern> {
        if tail.datum().is_null() {
            return Ok(Pattern::List(patterns));
        }
        let tail = Box::new(self.pattern(tail, level)?);
        Ok(Pattern::DottedList { patterns, tail })
    }

    fn patterns(
        &mut self,
        elements: &[Syntax<'gc>],
        level: usize,
        out: &mut Vec<Pattern>,
    ) -> Result<()> {
        let mut at = 0;
        while let Some(element) = elements.get(at) {
            if !(elements.get(at + 1)).is_some_and(|next| self.is_ellipsis(next)) {
                out.push(self.pattern(element, level)?);
                at += 1;
                continue;
            }
            let Ok(inner) = u8::try_from(level + 1) else {
                return invalid("Ellipsis nesting too deep (max 255 levels)");
            };
            self.max_level = self.max_level.max(level + 1);
            let first = self.variables.len();
            let subpattern = Box::new(self.pattern(element, level + 1)?);
            let vars = (first..self.variables.len()).map(|i| PVRef::new(inner, i as u16));
            out.push(Pattern::Ellipsis {
                subpattern,
                level: inner,
                num_following: elements.len() - at - 2,
                vars: vars.collect(),
            });
            at += 2;
        }
        Ok(())
    }

    fn variable(&mut self, x: &Syntax<'gc>, level: usize) -> Result<PVRef> {
        if self.variable_of(x).is_some() {
            let name = written(self.cx, x);
            return invalid(format!("Duplicate pattern variable: {name}"));
        }
        let Ok(index) = u16::try_from(self.variables.len()) else {
            let most = usize::from(u16::MAX) + 1;
            return invalid(format!("Too many pattern variables (max {most})"));
        };
        let variable = PVRef::new(level as u8, index);
        self.variables.push((*x, variable));
        Ok(variable)
    }

    fn variable_of(&self, x: &Syntax<'gc>) -> Option<PVRef> {
        let mut variables = self.variables.iter();
        variables
            .find(|(id, _)| self.cx.bound_identifiers_equal(id, x))
            .map(|(_, variable)| *variable)
    }

    // -- Templates.

    fn template(&mut self, x: &Syntax<'gc>, level: usize) -> Result<Part<'gc>> {
        self.within(x, "template", |this| this.open_template(x, level))
    }

    /// What builds `part`.
    fn made(&mut self, part: Part<'gc>) -> Template {
        match part {
            Part::Filled(template) => template,
            Part::Constant(x) => {
                let object = self.cx.alloc_syntax(&x);
                Template::Literal(self.hold(object))
            }
        }
    }

    fn open_template(&mut self, x: &Syntax<'gc>, level: usize) -> Result<Part<'gc>> {
        let datum = x.datum();
        if let Some(name) = self.cx.identifier_in(x) {
            let Some(variable) = self.variable_of(x) else {
                return Ok(Part::Constant(*x));
            };
            if variable.level() > level {
                return invalid(format!(
                    "Pattern variable {name} at level {} used at level {level}",
                    variable.level()
                ));
            }
            return Ok(Part::Filled(Template::Var(variable)));
        }
        if datum.is_pair() {
            let (elements, tail) = self.spine(x)?;
            // `(... template)`, whether or not it ends in a list's end, as
            // today's engine reads it.
            if let [first, escaped] = &elements[..]
                && self.is_ellipsis(first)
            {
                let part = self.escaped(escaped, level)?;
                return Ok(Part::Filled(self.made(part)));
            }
            let parts = self.templates(&elements, level)?;
            let tail = match tail.datum().is_null() {
                true => None,
                false => Some(self.template(&tail, level)?),
            };
            if let (Some(_), None | Some(Part::Constant(_))) = (constant(&parts), &tail) {
                return Ok(Part::Constant(*x));
            }
            let templates = parts.into_iter().map(|part| self.made(part)).collect();
            return Ok(Part::Filled(match tail {
                None => Template::List(templates),
                Some(tail) => Template::DottedList {
                    templates,
                    tail: Box::new(self.made(tail)),
                },
            }));
        }
        if datum.is_vector() {
            let elements = self.elements(x);
            // `#(... (x ...))`: a vector of what the escaped list has (#1388).
            if let [first, escaped] = &elements[..]
                && self.is_ellipsis(first)
            {
                let Some((elements, tail)) = self.cx.syntax_spine(escaped) else {
                    return Err(vector_escape());
                };
                if !tail.datum().is_null() {
                    return Err(vector_escape());
                }
                let was = std::mem::replace(&mut self.escaped, true);
                let parts = self.templates(&elements, level);
                self.escaped = was;
                let templates = parts?.into_iter().map(|part| self.made(part)).collect();
                return Ok(Part::Filled(Template::Vector(templates)));
            }
            let parts = self.templates(&elements, level)?;
            if constant(&parts).is_some() {
                return Ok(Part::Constant(*x));
            }
            let templates = parts.into_iter().map(|part| self.made(part)).collect();
            return Ok(Part::Filled(Template::Vector(templates)));
        }
        Ok(Part::Constant(*x))
    }

    /// A template in which no identifier is an ellipsis.
    fn escaped(&mut self, x: &Syntax<'gc>, level: usize) -> Result<Part<'gc>> {
        let was = std::mem::replace(&mut self.escaped, true);
        let part = self.template(x, level);
        self.escaped = was;
        part
    }

    /// The elements of a list or vector, each with the ellipses after it.
    fn templates(&mut self, elements: &[Syntax<'gc>], level: usize) -> Result<Vec<Part<'gc>>> {
        let mut parts = Vec::with_capacity(elements.len());
        let mut at = 0;
        while let Some(element) = elements.get(at) {
            let after = elements[at + 1..].iter();
            let nesting = after.take_while(|next| self.is_ellipsis(next)).count();
            at += 1 + nesting;
            let part = self.template(element, level + nesting)?;
            if nesting == 0 {
                parts.push(part);
                continue;
            }
            let subtemplate = self.made(part);
            let vars = collect_template_vars_at_level(&subtemplate, level + 1);
            let Some(deepest) = vars.last() else {
                return invalid("Ellipsis in template contains no pattern variables");
            };
            if deepest.level() < level + nesting {
                return invalid(format!(
                    "a template has {nesting} ellipses after {}, more than any pattern variable \
                     in it has in the pattern",
                    written(self.cx, element)
                ));
            }
            parts.push(Part::Filled(Template::Ellipsis {
                subtemplate: Box::new(subtemplate),
                // Neither is more than the deepest variable's level, a `u8`.
                level: (level + 1) as u8,
                nesting: nesting as u8,
                vars,
            }));
        }
        Ok(parts)
    }
}

/// Whether every one of `parts` stays as it was written.
fn constant(parts: &[Part<'_>]) -> Option<()> {
    let mut parts = parts.iter();
    parts
        .all(|part| matches!(part, Part::Constant(_)))
        .then_some(())
}

fn vector_escape() -> MacroError {
    MacroError::InvalidSyntax(
        "a vector template that escapes the ellipsis takes a list, as in #(... (template ...))"
            .to_string(),
    )
}

// ---- A use.

/// What a pattern variable matched: one part of the use, or, for each ellipsis
/// around it, what it matched in each repetition.
enum Matched<'gc> {
    One(Syntax<'gc>),
    Many(Vec<Matched<'gc>>),
}

/// A use of the macro `object`, and its rules `body`: one step. Answers what
/// takes its place, and the step's end, which is on all that the macro put
/// into it.
pub fn expand<'gc>(
    cx: &Cx<'gc>,
    meanings: &dyn Meanings<'gc>,
    object: Value<'gc>,
    body: &CompiledMacro,
    used: &Syntax<'gc>,
) -> Result<(Syntax<'gc>, Scope)> {
    let start = Scope::start();
    let used = cx.with_scope(used, start);
    for rule in &body.rules {
        let mut step = Step {
            cx,
            meanings,
            object,
            matched: (0..rule.num_pvars).map(|_| None).collect(),
        };
        if step.matches(&rule.pattern, &used) {
            let made = step.fill(&rule.template, &mut Vec::new())?;
            let made = cx.wrap_syntax(made, Home::Bare);
            let end = Scope::end_of(start);
            return Ok((cx.with_scope(&made, end), end));
        }
    }
    Err(MacroError::NoMatchingPattern(body.name.to_string()))
}

struct Step<'a, 'gc> {
    cx: &'a Cx<'gc>,
    meanings: &'a dyn Meanings<'gc>,
    object: Value<'gc>,
    /// What each pattern variable matched, by its index.
    matched: Vec<Option<Matched<'gc>>>,
}

impl<'gc> Step<'_, 'gc> {
    fn literal(&self, id: LiteralId) -> Value<'gc> {
        let literal = self.cx.macro_literal(self.object, id);
        literal.expect("a macro holds the literals its rules name")
    }

    fn matches(&mut self, pattern: &Pattern, x: &Syntax<'gc>) -> bool {
        ensure_sufficient_stack_if(pattern.is_nested(), || self.matches_open(pattern, x))
    }

    fn matches_open(&mut self, pattern: &Pattern, x: &Syntax<'gc>) -> bool {
        match pattern {
            Pattern::Wildcard => true,
            Pattern::Var(variable) => {
                self.matched[variable.index()] = Some(Matched::One(*x));
                true
            }
            Pattern::Literal(id) => {
                let literal = self.literal(*id);
                match self.cx.syntax(literal) {
                    Some(name) => {
                        self.cx.identifier_in(x).is_some()
                            && self.meanings.same_binding(self.cx, &name, x)
                    }
                    None => self.cx.tagged_values_equal(literal, x.datum()),
                }
            }
            Pattern::List(patterns) => match self.cx.syntax_spine(x) {
                Some((elements, tail)) if tail.datum().is_null() => {
                    self.match_elements(patterns, &elements)
                }
                _ => false,
            },
            Pattern::Vector(patterns) => {
                if !x.datum().is_vector() {
                    return false;
                }
                let elements = self.cx.vector_elements(x.datum());
                let elements = elements.iter().map(|y| self.cx.syntax_part(x, y));
                let elements: Vec<_> = elements.collect();
                self.match_elements(patterns, &elements)
            }
            Pattern::DottedList { patterns, tail } => {
                // An ellipsis takes every element there is, and the tail is
                // what ends the list. Without one the tail is all that is left.
                if patterns.iter().any(Pattern::is_ellipsis) {
                    let Some((elements, end)) = self.cx.syntax_spine(x) else {
                        return false;
                    };
                    return self.match_elements(patterns, &elements) && self.matches(tail, &end);
                }
                let mut rest = *x;
                for pattern in patterns {
                    let Some((car, cdr)) = self.cx.try_pair(rest.datum()) else {
                        return false;
                    };
                    let first = self.cx.syntax_part(&rest, car);
                    if !self.matches(pattern, &first) {
                        return false;
                    }
                    rest = self.cx.syntax_part(&rest, cdr);
                }
                self.matches(tail, &rest)
            }
            Pattern::Ellipsis { .. } => {
                unreachable!("an ellipsis is matched by the list it is in")
            }
        }
    }

    fn match_elements(&mut self, patterns: &[Pattern], elements: &[Syntax<'gc>]) -> bool {
        let Some(at) = patterns.iter().position(Pattern::is_ellipsis) else {
            return patterns.len() == elements.len()
                && (patterns.iter().zip(elements)).all(|(p, x)| self.matches(p, x));
        };
        let Pattern::Ellipsis {
            subpattern, vars, ..
        } = &patterns[at]
        else {
            unreachable!("just found");
        };
        let Some(repeated) = (elements.len() + 1).checked_sub(patterns.len()) else {
            return false;
        };
        let (before, rest) = elements.split_at(at);
        let (repeated, after) = rest.split_at(repeated);
        if !(patterns[..at].iter().zip(before)).all(|(p, x)| self.matches(p, x))
            || !(patterns[at + 1..].iter().zip(after)).all(|(p, x)| self.matches(p, x))
        {
            return false;
        }
        let mut collected: Vec<Vec<Matched<'gc>>> =
            (vars.iter().map(|_| Vec::with_capacity(repeated.len()))).collect();
        for x in repeated {
            if !self.matches(subpattern, x) {
                return false;
            }
            for (of_variable, variable) in collected.iter_mut().zip(vars) {
                let one = self.matched[variable.index()].take();
                of_variable.push(one.expect("a pattern that matches binds its variables"));
            }
        }
        for (of_variable, variable) in collected.into_iter().zip(vars) {
            self.matched[variable.index()] = Some(Matched::Many(of_variable));
        }
        true
    }

    /// What `variable` matched in the repetitions that `places` names, the
    /// outermost first, at the first `levels` of its ellipses.
    fn matched_at(&self, variable: PVRef, levels: usize, places: &[usize]) -> &Matched<'gc> {
        let mut found = self.matched[variable.index()]
            .as_ref()
            .expect("a rule that matches binds its variables");
        for &place in &places[..levels] {
            let Matched::Many(repetitions) = found else {
                unreachable!("a variable has as many levels as ellipses after it");
            };
            found = &repetitions[place];
        }
        found
    }

    /// What `template` builds. `places` names the repetition of each ellipsis
    /// around it, the outermost first.
    fn fill(&self, template: &Template, places: &mut Vec<usize>) -> Result<Value<'gc>> {
        ensure_sufficient_stack_if(template.is_nested(), || match template {
            Template::Literal(id) => Ok(self.literal(*id)),
            Template::Var(variable) => match self.matched_at(*variable, variable.level(), places) {
                Matched::One(x) => Ok(self.cx.alloc_syntax(x)),
                Matched::Many(_) => unreachable!("a variable has no more levels than it says"),
            },
            Template::List(templates) => {
                let elements = self.fill_all(templates, places)?;
                Ok(self.cx.list_from_iter(elements))
            }
            Template::DottedList { templates, tail } => {
                let elements = self.fill_all(templates, places)?;
                let tail = self.fill(tail, places)?;
                Ok(self.cx.list_from_iter_with_tail(elements, tail))
            }
            Template::Vector(templates) => {
                let elements = self.fill_all(templates, places)?;
                Ok(self.cx.alloc_vector(elements))
            }
            Template::Ellipsis { .. } | Template::Symbol(_) => {
                unreachable!("an ellipsis is filled by the list it is in, and no name stands alone")
            }
        })
    }

    fn fill_all(&self, templates: &[Template], places: &mut Vec<usize>) -> Result<Vec<Value<'gc>>> {
        let mut out = Vec::with_capacity(templates.len());
        for template in templates {
            match template {
                Template::Ellipsis {
                    subtemplate,
                    nesting,
                    vars,
                    ..
                } => self.repeat(subtemplate, usize::from(*nesting), vars, places, &mut out)?,
                _ => out.push(self.fill(template, places)?),
            }
        }
        Ok(out)
    }

    /// `template` with `nesting` ellipses after it, the first of which is the
    /// outermost: its results, in one row.
    fn repeat(
        &self,
        template: &Template,
        nesting: usize,
        vars: &[PVRef],
        places: &mut Vec<usize>,
        out: &mut Vec<Value<'gc>>,
    ) -> Result<()> {
        let level = places.len() + 1;
        let mut times = None;
        for variable in vars.iter().filter(|variable| variable.level() >= level) {
            let Matched::Many(repetitions) = self.matched_at(*variable, level - 1, places) else {
                unreachable!("the variable has this level");
            };
            let count = repetitions.len();
            match times {
                Some(expected) if expected != count => {
                    let error = ExpandError::InconsistentRepetition {
                        expected,
                        actual: count,
                    };
                    return Err(MacroError::ExpansionError(error.to_string()));
                }
                _ => times = Some(count),
            }
        }
        for place in 0..times.expect("a template with an ellipsis has a variable for it") {
            places.push(place);
            let done = match nesting {
                1 => self.fill(template, places).map(|value| out.push(value)),
                _ => self.repeat(template, nesting - 1, vars, places, out),
            };
            places.pop();
            done?;
        }
        Ok(())
    }
}
