//! Helper methods for the pattern/template compiler
//!
//! This module contains utility functions used throughout pattern and template
//! compilation, including symbol extraction, literal checking, and list traversal.

use super::super::{IdentifierKey, Site};
use super::{Compiler, Ellipsis};
use crate::error::MacroError;
use patina_core::{CoreForm, Cx, SpineEnd, Value};
use patina_runtime::PVRef;

impl<'gc> Compiler<'_, 'gc> {
    /// Add a pattern variable and assign it a PVREF
    ///
    /// # Arguments
    /// - `key`: The variable's identity — name plus the scopes it was written with
    /// - `level`: Ellipsis nesting level
    ///
    /// # Returns
    /// The assigned PVREF
    pub(super) fn add_pvar(
        &mut self,
        key: IdentifierKey,
        level: usize,
    ) -> Result<PVRef, MacroError> {
        if self.pvars.contains_key(&key) {
            return Err(MacroError::InvalidSyntax(format!(
                "Duplicate pattern variable: {}",
                key.name
            )));
        }

        let Ok(index) = u16::try_from(self.pvar_count) else {
            return Err(MacroError::InvalidSyntax(format!(
                "Too many pattern variables (max {})",
                usize::from(u16::MAX) + 1
            )));
        };

        // A level is one that `compile_ellipsis_pattern` let through.
        let pvref = PVRef::new(level as u8, index);
        self.pvars.insert(key, pvref);
        self.pvar_count += 1;

        Ok(pvref)
    }

    /// The identity of an identifier-or-symbol form, or `None` for anything else.
    pub(super) fn identifier_key(&self, cx: &Cx<'gc>, form: Value<'gc>) -> Option<IdentifierKey> {
        IdentifierKey::from_cx(form, cx)
    }

    /// Whether an identifier is one of this macro's literals.
    ///
    /// Membership is by identity, so `key` must equal a literal in **both**
    /// name and scopes — see [`IdentifierKey`] for why the name alone is not
    /// enough.
    pub(super) fn is_literal_key(&self, key: &IdentifierKey) -> bool {
        self.literal_keys.contains(key)
    }

    /// Whether `form` is an identifier that is bound to `keyword`, `...` or
    /// `_`, where the macro is defined.
    ///
    /// R7RS 4.3.2 identifies both by their **binding**. So in a scope that
    /// binds `...`, as `(let ((... 'dots)) …)`, or in a library that does not
    /// import it, `(_ a b ...)` is a three-variable pattern; and under another
    /// name, `(rename (scheme base) (... ___))`, it is an ellipsis still
    /// (#1623; Chez and chibi agree).
    ///
    /// The question is asked per token, not per macro. A macro defined where
    /// `...` *is* the ellipsis can generate one used where it is not:
    /// `(... ...)` escapes an ellipsis into a generated `syntax-rules`, and
    /// that token must keep working. Deciding once for a whole macro was #111
    /// and lost the introduced ellipsis; deciding from the enclosing bindings'
    /// scope sets was #114 and could not tell a token's own scopes from
    /// unioned ones.
    pub(super) fn is_keyword(&self, cx: &Cx<'gc>, form: Value<'gc>, keyword: CoreForm) -> bool {
        let Some(name) = cx.get_symbol_or_identifier_name(form) else {
            return false;
        };
        let Some(env) = self.env.as_ref().filter(|_| !self.keywords_by_name) else {
            return name == keyword.name();
        };
        let site = Site {
            env,
            scopes: &self.definition_scopes,
            relinked: self.relinked,
        };
        site.value_of(form, name, cx)
            .is_some_and(|value| cx.get_core_syntax(value) == Some(keyword))
    }

    /// Whether `form` is an ellipsis in this macro.
    ///
    /// R7RS 4.3.2: "Literals have priority over ellipsis." So one that is also
    /// in the literals list is not.
    pub(super) fn is_ellipsis(&self, cx: &Cx<'gc>, form: Value<'gc>) -> bool {
        let found = match &self.ellipsis {
            Ellipsis::Escaped => false,
            Ellipsis::Keyword => self.is_keyword(cx, form, CoreForm::Ellipsis),
            Ellipsis::Declared(declared) => {
                cx.get_symbol_or_identifier_name(form) == Some(&*declared.name)
                    && self.identifier_key(cx, form).as_ref() == Some(declared)
            }
        };
        found
            && !self
                .identifier_key(cx, form)
                .is_some_and(|key| self.is_literal_key(&key))
    }

    /// Check if a form is a SUBSTITUTED identifier from outer macro expansion.
    ///
    /// After the flip-scope algorithm in macro expansion:
    /// - Substituted values (from pattern variables): end up with EMPTY scopes
    ///   (they had the macro_scope before flip, which got removed)
    /// - Introduced identifiers (from template): end up with NON-EMPTY scopes
    ///   (they had empty scopes before flip, macro_scope got added)
    ///
    /// Only the template compiler uses this now, to decide how to emit an
    /// identifier that is *not* this rule's pattern variable: a substituted one
    /// already carries the identity the outer macro gave it and is emitted
    /// verbatim, while any other identifier gets this macro's definition scopes.
    ///
    /// Pattern compilation does not consult it. Classification there is by the
    /// literals list, and pattern-variable identity is (name, scopes) -- which
    /// distinguishes substituted from introduced identifiers without a
    /// provenance test.
    pub(super) fn is_substituted_from_outer_macro(&self, cx: &Cx<'gc>, form: Value<'gc>) -> bool {
        // Program readers use distinct written identifiers for source spans.
        // They have ordinary symbol semantics here; only expansion identifiers
        // arrived from somewhere else. Their scopes are the context they came from,
        // whether that is a macro defined in some inner scope (a non-empty set)
        // or one defined at top level (an empty one).
        //
        // It used to hold only for the empty case, which quietly made the
        // top-level macro the *only* one whose introduced text kept its
        // identity. A macro defined inside a scope had its text re-tagged with
        // the definition scopes of whatever macro it was generating, and once a
        // local variable became a real binding that re-tagging was enough to
        // capture it: `def-mid`'s template `if`, expanded inside
        // `(let ((if 'shadowed)) …)`, resolved to the *variable*.
        cx.get_identifier_data_any(form).is_some() && !cx.is_source_identifier(form)
    }

    /// Collect items from a list
    ///
    /// Returns (items, tail) where tail is Some(value) for improper lists. A
    /// circular list is refused: the walk used to follow one forever (#459).
    pub(super) fn collect_list_items(
        &self,
        cx: &Cx<'gc>,
        expr: Value<'gc>,
    ) -> Result<(Vec<Value<'gc>>, Option<Value<'gc>>), MacroError> {
        match cx.spine(expr) {
            (items, SpineEnd::Null) => Ok((items, None)),
            (items, SpineEnd::Improper(tail)) => Ok((items, Some(tail))),
            (_, SpineEnd::Circular) => Err(MacroError::InvalidSyntax(format!(
                "a syntax-rules pattern or template cannot be a circular list: {}",
                cx.format(expr)
            ))),
        }
    }

    /// Check if the item at the given index is followed by an ellipsis
    pub(super) fn is_followed_by_ellipsis(
        &self,
        cx: &Cx<'gc>,
        items: &[Value<'gc>],
        index: usize,
    ) -> bool {
        index + 1 < items.len() && self.is_ellipsis(cx, items[index + 1])
    }
}
