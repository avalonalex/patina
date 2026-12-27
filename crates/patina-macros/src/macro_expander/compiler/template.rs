//! Template compilation for syntax-rules
//!
//! This module handles compilation of Scheme syntax-rules templates into
//! PVREF-based Template representations.

use super::Compiler;
use crate::error::MacroError;
use crate::macro_expander::utils::collect_template_vars_at_level;
use crate::macro_expander::{Identifier, Template};
use patina_core::source_document::ExpansionChain;
use patina_core::{Cx, Value};
use patina_runtime::{PVRef, ScopeSet};

impl<'gc> Compiler<'gc> {
    /// Compile a template at the given ellipsis level
    ///
    /// Based on Gauche's template compilation (macro.c:400+).
    pub fn compile_template(
        &mut self,
        cx: &mut Cx<'gc>,
        form: Value<'gc>,
        level: usize,
    ) -> Result<Template, MacroError> {
        // A template met again inside itself — a datum label can write one — is
        // refused, rather than compiled until the stack overflows (#459), and
        // so is one nested past the limit code is held to (#617).
        let compound = form.is_pair() || form.is_vector();
        if compound && self.open.depth() >= patina_core::walk::MAX_FORM_DEPTH {
            return Err(MacroError::NestedTooDeeply);
        }
        if compound && !self.open.enter(form.tagged()) {
            return Err(MacroError::InvalidSyntax(format!(
                "a syntax-rules template cannot contain itself: {}",
                cx.format(form)
            )));
        }
        let compiled = patina_core::walk::ensure_sufficient_stack_if(compound, || {
            self.compile_template_node(cx, form, level)
        })
        .map(|mut template| {
            if let Template::Symbol(identifier) = &mut template {
                // Every use introduces the identifier with this location,
                // and extends its expansion chain, whichever form it is in
                // (`ExpansionChain::for_template`, #612).
                identifier.source = cx.source(form).map(|mut loc| {
                    if let Some(span) = &mut loc.span {
                        span.expansion_chain = span
                            .expansion_chain
                            .as_ref()
                            .map(ExpansionChain::for_template);
                    }
                    loc
                });
                // The symbol every use's identifier carries, held by the
                // macro object as a literal, so that no use looks its
                // spelling up (#790).
                let symbol = cx.intern_symbol(identifier.name());
                identifier.set_symbol(self.literal_id(symbol));
            }
            template
        });
        if compound {
            self.open.leave();
        }
        compiled
    }

    /// The identifier the macro object holds for `form`, an identifier a
    /// template keeps as a literal: a copy whose expansion chain is marked
    /// this template's (`ExpansionChain::for_template`), so that every use,
    /// in whichever form, extends it; or `form` itself where it has no
    /// chain to hold. A copy, since `form` may be an identifier another
    /// context made and another holder shares, whose location is not
    /// rewritten in place (#791).
    fn held_for_template(&mut self, cx: &mut Cx<'gc>, form: Value<'gc>) -> Value<'gc> {
        if let Some(&held) = self.held_literals.get(&form) {
            return held;
        }
        let held = (|| {
            let mut loc = cx.source(form)?;
            let span = loc.span.as_mut()?;
            let chain = span.expansion_chain.as_ref()?;
            span.expansion_chain = Some(chain.for_template());
            cx.alloc_identifier_relocated(form, &loc)
        })()
        .unwrap_or(form);
        self.held_literals.insert(form, held);
        held
    }

    /// [`Self::compile_template`] for one node, inside the ones `open` holds.
    fn compile_template_node(
        &mut self,
        cx: &mut Cx<'gc>,
        form: Value<'gc>,
        level: usize,
    ) -> Result<Template, MacroError> {
        // Handle all identifier types (Symbol, Identifier). Every leaf of every
        // template reaches here, so the identity is read once and reused.
        if let Some(key) = self.identifier_key(cx, form) {
            let s = key.name.clone();

            // The spelling an enclosing `(... template)` suspended. It
            // becomes a literal Symbol value so a nested `syntax-rules` this
            // template generates receives it as data and can recognise it as
            // its own ellipsis — carrying this macro's definition scopes, so
            // it stays an ellipsis where it lands. Emitted bare, the token
            // would be read against the *use* site's bindings, and `(let
            // ((... 'dots)) (def-first f))` would produce a macro with no
            // ellipsis at all. Stamped even when the scope set is empty:
            // what the later compiler reads is that the token is an
            // identifier at all, which is what says it was introduced here.
            //
            // Checked before the pattern-variable case, as the escape's own
            // walker did.
            //
            // Not where relinking renamed it (#837): a generator's private
            // name, which the macro it makes declares as its ellipsis. The
            // name is made up, and only the token itself, kept below, says
            // what it means and what it is as data (#887).
            if self.escaped_ellipsis.as_ref() == Some(&s) && !cx.is_relinked_identifier(form) {
                let stamped = cx.alloc_identifier(s.clone(), self.definition_scopes.clone());
                return Ok(self.make_literal_template(stamped));
            }

            // Check if it's a pattern variable.
            //
            // This runs BEFORE the substituted-identifier case below. An
            // identifier substituted by an outer expansion can legitimately be
            // this rule's own pattern variable -- the pattern compiler
            // classifies it by the literals list alone -- and a rule's own
            // pattern variable always wins over its spelling.
            if let Some(&pvref) = self.pvars.get(&key) {
                // Verify level is valid
                if pvref.level() > level {
                    return Err(MacroError::InvalidSyntax(format!(
                        "Pattern variable {} at level {} used at level {}",
                        s,
                        pvref.level(),
                        level
                    )));
                }
                return Ok(Template::Var(pvref));
            }

            // An identifier substituted by an outer expansion, and not this
            // rule's pattern variable, keeps the identity the outer macro gave
            // it. Emitting it verbatim preserves that; re-tagging it with this
            // macro's definition scopes would rebind it to the wrong context
            // — a generator's `if` landing inside `(let ((if …)) …)` must
            // stay the special form
            // (`a_generated_macro_keeps_its_keywords_inside_a_binding_of_that_name`).
            //
            // Except when it carries no scopes at all. That is a user's
            // symbol that passed through a pattern variable: the expander
            // made it an identifier and the output flip left it with
            // nothing, and what such a token stands in is the context it now
            // sits in — exactly what a symbol written here would get below.
            // A `letrec-syntax` a template generates, whose keyword arrived
            // through a pattern variable and whose transformer references
            // it, needs this: verbatim, the reference carried nothing of the
            // `letrec-syntax`'s scope and could only ever be found by the
            // by-name fallback the desugarer no longer has.
            if self.is_substituted_from_outer_macro(cx, form) {
                if key.scopes.is_empty() && !self.definition_scopes.is_empty() {
                    let scopes = self.definition_scopes.clone();
                    return Ok(Template::Symbol(Identifier::with_scopes(s, scopes)));
                }
                // Verbatim, but not forgotten: it is still a reference this
                // macro makes, and the relinker has to hear of it to carry
                // it back to the definition site — a `Template::Literal` is
                // otherwise invisible to it, which left a generated macro
                // unable to reach its own library from outside (#402).
                let seen = self.inherited_identifiers.entry(s).or_default();
                if !seen.contains(&key.scopes) {
                    seen.push(key.scopes);
                }
                // Each use introduces a copy of it, which inherits its
                // location and so its expansion chain: the chain is this
                // template's from now on, for every use to extend (#612).
                let held = self.held_for_template(cx, form);
                return Ok(self.make_literal_template(held));
            }

            // Not a pattern variable - apply hygiene handling
            if !self.definition_scopes.is_empty() {
                // Only a plain symbol reaches here — text written in *this*
                // macro — so this macro's definition scopes are the whole
                // answer and there is nothing of the token's own to keep.
                //
                // What used to be kept, by unioning, was the identity of an
                // identifier an outer expansion introduced: chibi-match's
                // per-variable `p-ls` temporaries are spelled alike and
                // distinguished only by their expansion scopes, and stamping
                // them all with one definition scope set made match-letrec bind
                // two variables to one temporary. Those tokens now return above
                // as literals, which preserves their identity outright rather
                // than by adding to it, so the union had nothing left to do —
                // `test_generated_template_capture_keeps_expansions_distinct`
                // is what holds this down.
                let scopes = self.definition_scopes.clone();
                return Ok(Template::Symbol(Identifier::with_scopes(s, scopes)));
            } else {
                // Fall back to marks-and-ribs hygiene (no scopes available)
                let should_capture = self
                    .env
                    .as_ref()
                    .is_some_and(|env| cx.lookup(env, &s).is_some());

                if should_capture {
                    return Ok(Template::Symbol(Identifier::with_scopes(
                        s,
                        ScopeSet::new(),
                    )));
                } else {
                    return Ok(Template::Symbol(Identifier::new(s)));
                }
            }
        }

        // Check for pair
        let is_pair = form.is_pair();
        if is_pair {
            let (items, tail) = self.collect_list_items(cx, form)?;

            // An ellipsis escape written inside a quote: `'(... template)`.
            //
            // This is the only thing a `(quote datum)` template needs looked
            // at specially. The datum itself is compiled like any other list,
            // so its symbols are renamed and the evaluator strips them back
            // to symbols — which is also why the check is confined to
            // quasiquote depth zero: within a quasiquote, `(quote b)` is two
            // symbols of data and an `unquote` inside it is still evaluated,
            // `` `(a '(b ,x)) `` being `(a (quote (b <x>)))`.
            if self.quasiquote_depth == 0
                && items.len() == 2
                && self
                    .extract_symbol_name(cx, items[0])
                    .map(|s| s.as_ref() == "quote")
                    .unwrap_or(false)
                && tail.is_none()
            {
                // Check for ellipsis escape inside quote: '(... template)
                let is_inner_pair = items[1].is_pair();
                if is_inner_pair {
                    let inner_result = self.collect_list_items(cx, items[1]);
                    if let Ok((inner_items, None)) = &inner_result
                        && inner_items.len() == 2
                        && self.is_ellipsis(cx, inner_items[0])
                    {
                        // Ellipsis escape inside quote
                        let inner_template =
                            self.compile_quote_template_escaped(cx, inner_items[1], level)?;

                        let head = self.compile_template(cx, items[0], level)?;
                        return Ok(Template::List(vec![head, inner_template]));
                    }
                }

                // No escape: fall through, and compile the whole form as the
                // list it is.
                //
                // A shortcut used to sit here, emitting the datum verbatim
                // when it held no pattern variable of *this* macro. That is
                // wrong for a macro that writes a macro — the inner
                // `syntax-rules`'s variable is not the outer's — and the
                // ordinary path keeps what the shortcut was written for,
                // since `quote` at the head is a reference like any other and
                // resolves where the macro was defined (Larceny family 33).
                // Triage family 13 has the repro and the reasoning.
            }

            // Check for ellipsis escape: (... template)
            if items.len() == 2 && self.is_ellipsis(cx, items[0]) {
                // Ellipsis escape - compile inner template with ellipsis disabled
                return self.compile_with_escaped_ellipsis(cx, items[1], level);
            }

            // Track quasiquote nesting for the quote check above. The old
            // depth is saved and put back rather than re-derived by negating
            // a delta, and the result is bound before it is put back, so no
            // path out of the arms can leave the depth raised.
            let saved_depth = self.quasiquote_depth;
            self.quasiquote_depth = self.quasiquote_depth_inside(cx, &items, tail);
            let compiled = if let Some(tail_value) = tail {
                // Dotted list template
                self.compile_dotted_template(cx, &items, tail_value, level)
            } else {
                // Regular list template
                self.compile_list_template(cx, &items, level)
            };
            self.quasiquote_depth = saved_depth;
            compiled
        } else if form.is_null() {
            Ok(Template::List(vec![]))
        } else if form.is_vector() {
            // Vector
            let elements = cx.vector_elements(form).to_vec();
            // Vector templates carry ellipses just like list ones -- `#(x ...)`
            // is valid -- so this shares the ellipsis-aware item compiler.
            let templates = self.compile_template_items(cx, &elements, level)?;
            Ok(Template::Vector(templates))
        } else {
            // Literal value
            Ok(self.make_literal_template(form))
        }
    }

    /// The quasiquote depth the elements of a list with these items stand
    /// at: one deeper under a `quasiquote` head, one shallower under
    /// `unquote` or `unquote-splicing` (never below zero), otherwise the
    /// depth this list stands at.
    ///
    /// The head name is read as a borrow, so a two-element list that is
    /// neither costs no allocation.
    fn quasiquote_depth_inside(
        &self,
        cx: &Cx<'gc>,
        items: &[Value<'gc>],
        tail: Option<Value<'gc>>,
    ) -> u32 {
        let depth = self.quasiquote_depth;
        if items.len() != 2 || tail.is_some() {
            return depth;
        }
        match cx.get_symbol_or_identifier_name(items[0]) {
            Some("quasiquote") => depth + 1,
            Some("unquote") | Some("unquote-splicing") => depth.saturating_sub(1),
            _ => depth,
        }
    }

    /// Compile a list template, detecting ellipsis and double ellipsis
    pub(super) fn compile_list_template(
        &mut self,
        cx: &mut Cx<'gc>,
        items: &[Value<'gc>],
        level: usize,
    ) -> Result<Template, MacroError> {
        let templates = self.compile_template_items(cx, items, level)?;
        Ok(Template::List(templates))
    }

    /// Compile a dotted list template: (a b . rest)
    pub(super) fn compile_dotted_template(
        &mut self,
        cx: &mut Cx<'gc>,
        items: &[Value<'gc>],
        tail: Value<'gc>,
        level: usize,
    ) -> Result<Template, MacroError> {
        // The items before the dot can themselves carry ellipses: `(x ... . tail)`
        // is a valid R7RS template (R7RS 4.3.2), so this has to go through the
        // same ellipsis-aware path as the proper-list case. Compiling each item
        // directly at `level` instead would report any ellipsis variable as
        // "level 1 used at level 0".
        let templates = self.compile_template_items(cx, items, level)?;

        let tail_template = Box::new(self.compile_template(cx, tail, level)?);

        Ok(Template::DottedList {
            templates,
            tail: tail_template,
        })
    }

    /// Compile a sequence of template items, handling ellipsis and double ellipsis
    pub(super) fn compile_template_items(
        &mut self,
        cx: &mut Cx<'gc>,
        items: &[Value<'gc>],
        level: usize,
    ) -> Result<Vec<Template>, MacroError> {
        let mut templates = Vec::new();
        let mut i = 0;

        while i < items.len() {
            if self.is_followed_by_ellipsis(cx, items, i) {
                // Found ellipsis in template - check for consecutive ellipses
                let (ellipsis_template, skip_count) =
                    self.compile_ellipsis_template(cx, items[i], &items[i + 1..], level)?;
                templates.push(ellipsis_template);
                i += 1 + skip_count; // Skip item and ellipses
            } else {
                templates.push(self.compile_template(cx, items[i], level)?);
                i += 1;
            }
        }

        Ok(templates)
    }

    /// Compile an ellipsis template (item ... or item ... ...)
    ///
    /// Returns the compiled template and the number of ellipses consumed.
    pub(super) fn compile_ellipsis_template(
        &mut self,
        cx: &mut Cx<'gc>,
        item: Value<'gc>,
        rest: &[Value<'gc>],
        level: usize,
    ) -> Result<(Template, usize), MacroError> {
        // Count consecutive ellipses for double ellipsis support (SRFI-149)
        let nesting = self.count_consecutive_ellipses(cx, rest);

        // Compile the base template at deepest level
        let subtemplate = self.compile_template(cx, item, level + nesting as usize)?;

        // Collect variables that should iterate
        let vars = collect_template_vars_at_level(&subtemplate, level + 1);

        if vars.is_empty() {
            return Err(MacroError::InvalidSyntax(
                "Ellipsis in template contains no pattern variables".to_string(),
            ));
        }

        // Verify variables are at appropriate levels for nesting
        self.verify_ellipsis_nesting(&vars, level, nesting as usize)?;

        let template = Template::Ellipsis {
            subtemplate: Box::new(subtemplate),
            level: (level + 1) as u8,
            nesting,
            vars,
        };

        Ok((template, nesting as usize))
    }

    /// Count consecutive ellipses starting from the beginning of items
    pub(super) fn count_consecutive_ellipses(&self, cx: &Cx<'gc>, items: &[Value<'gc>]) -> u8 {
        let mut count = 0u8;
        for item in items {
            if self.is_ellipsis(cx, *item) {
                count += 1;
            } else {
                break;
            }
        }
        count
    }

    /// Verify that template variables are at valid levels for ellipsis nesting
    pub(super) fn verify_ellipsis_nesting(
        &self,
        vars: &[PVRef],
        base_level: usize,
        _nesting: usize,
    ) -> Result<(), MacroError> {
        let has_valid_var = vars.iter().any(|pv| pv.level() > base_level);

        if !has_valid_var {
            return Err(MacroError::InvalidSyntax(format!(
                "Invalid ellipsis nesting: no variables above level {} to drive iteration",
                base_level
            )));
        }

        Ok(())
    }
}
