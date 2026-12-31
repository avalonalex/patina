//! Ellipsis escape handling for template compilation
//!
//! This module handles the special case of ellipsis escape in templates:
//! `(... template)` where the ellipsis symbol should be treated literally.

use super::Compiler;
use crate::error::MacroError;
use crate::macro_expander::Template;
use patina_core::{Cx, Value};

impl<'gc> Compiler<'gc> {
    /// Compile a template with the ellipsis temporarily disabled
    ///
    /// Used for ellipsis escape: `(... template)`
    ///
    /// When the ellipsis is escaped it becomes a literal template value, so the
    /// inner `syntax-rules` of a nested macro definition receives it as data and
    /// can recognize it as its own ellipsis.
    pub(super) fn compile_with_escaped_ellipsis(
        &mut self,
        cx: &mut Cx<'gc>,
        form: Value<'gc>,
        level: usize,
    ) -> Result<Template, MacroError> {
        // Disable the ellipsis and record the spelling it had, then compile
        // the form as the ordinary template it is: with `self.ellipsis` gone
        // `is_ellipsis` answers `false` everywhere (`helpers.rs`), so
        // `compile_template`'s ellipsis branches are inert, and its
        // identifier branch picks the suspended spelling out by the field
        // set here. A quoted `'(... t)` comes here too: `quote` turns the
        // identifiers of what it holds into symbols, as it does for any
        // template's. There were walkers of their own for both cases, and
        // each had drifted from this one: under an escape every symbol came
        // out a bare literal, neither hygienic nor relinkable, and under a
        // quote a dotted list was refused (#1388).
        //
        // The result is bound before the fields are restored, so an error
        // inside the escape restores them too.
        let saved_ellipsis = self.ellipsis.take();
        let saved_escaped = self.escaped_ellipsis.take();
        self.escaped_ellipsis = saved_ellipsis.clone();

        let result = self.compile_template(cx, form, level);

        self.ellipsis = saved_ellipsis;
        self.escaped_ellipsis = saved_escaped;

        result
    }
}
