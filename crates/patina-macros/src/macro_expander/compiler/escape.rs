//! Ellipsis escape handling for template compilation
//!
//! This module handles the special case of ellipsis escape in templates:
//! `(... template)` where the ellipsis symbol should be treated literally.

use super::{Compiler, Ellipsis};
use crate::error::MacroError;
use crate::macro_expander::Template;
use patina_core::{Cx, Value};

impl<'gc> Compiler<'_, 'gc> {
    /// Compile a template with the ellipsis temporarily disabled
    ///
    /// Used for ellipsis escape: `(... template)`
    ///
    /// What was an ellipsis is an identifier of the template like any other in
    /// there, so a `syntax-rules` that the template generates gets it with the
    /// binding it has here, and by that it is the ellipsis there too.
    pub(super) fn compile_with_escaped_ellipsis(
        &mut self,
        cx: &mut Cx<'gc>,
        form: Value<'gc>,
        level: usize,
    ) -> Result<Template, MacroError> {
        // With no ellipsis, the form is compiled as the ordinary template it
        // is. A quoted `'(... t)` comes here too: `quote` turns the
        // identifiers of what it holds into symbols, as it does for any
        // template's. There were walkers of their own for both cases, and
        // each had drifted from this one: under an escape every symbol came
        // out a bare literal, neither hygienic nor relinkable, and under a
        // quote a dotted list was refused (#1388).
        //
        // The result is bound before the field is restored, so an error
        // inside the escape restores it too.
        let saved = std::mem::replace(&mut self.ellipsis, Ellipsis::Escaped);
        let result = self.compile_template(cx, form, level);
        self.ellipsis = saved;
        result
    }
}
