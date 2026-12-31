//! Ellipsis expansion for templates: `x ...`, and `x ... ...` with any number
//! of them after one another.

use super::Expander;
use super::error::ExpandError;
use crate::macro_expander::Template;
use patina_core::{Cx, Value};
use patina_runtime::{MatchEnv, MatchValue, PVRef};

/// Context for ellipsis expansion operations
///
/// This struct consolidates the parameters needed for ellipsis expansion,
/// reducing the number of arguments passed to helper functions.
pub(super) struct EllipsisContext<'a, 'gc> {
    /// The template to expand repeatedly
    pub subtemplate: &'a Template,
    /// The match environment containing bound values
    pub env: &'a MatchEnv<'gc>,
    /// Current indices into nested branches for outer ellipsis levels
    pub indices: &'a [usize],
    /// The pattern variables of the subtemplate that have the first of these
    /// ellipses, or more, around them in the pattern
    pub vars: &'a [PVRef],
    /// The level of the first of these ellipses: 1 where no other is around it
    pub level: u8,
    /// How many ellipses follow the subtemplate: 1 for `x ...`
    pub nesting: u8,
    /// Whether we're inside a (quote ...) form
    pub inside_quote: bool,
}

impl<'gc> Expander<'gc> {
    /// Expand a template that ellipses follow, and add each repetition to
    /// `out`.
    ///
    /// Each ellipsis is one level, and `x ... ...` is a loop inside a loop
    /// whose results are not grouped: `(x ... ...)` is `((x ...) ...)` with
    /// the inner lists appended (#1388).
    ///
    /// # Indices
    ///
    /// The `indices` array tracks our position in nested branch structures.
    /// For example, with pattern `((x ...) ...)` matching `((1 2) (3 4 5))`:
    ///
    /// - `x` is bound to `Branch([Branch([1, 2]), Branch([3, 4, 5])])`
    /// - At iteration 1 of the outer `...`, `indices = [_, 1]`
    /// - At iteration 2 of the inner `...` in there, `indices = [_, 1, 2]`,
    ///   where `x` is `5`
    pub(super) fn expand_ellipsis(
        &self,
        cx: &mut Cx<'gc>,
        ctx: &EllipsisContext<'_, 'gc>,
        out: &mut Vec<Value<'gc>>,
    ) -> Result<(), ExpandError> {
        let mut indices = ctx.indices.to_vec();
        self.expand_level(cx, ctx, ctx.level as usize, &mut indices, out)
    }

    /// The ellipsis at `level`, with every one that follows it.
    fn expand_level(
        &self,
        cx: &mut Cx<'gc>,
        ctx: &EllipsisContext<'_, 'gc>,
        level: usize,
        indices: &mut Vec<usize>,
        out: &mut Vec<Value<'gc>>,
    ) -> Result<(), ExpandError> {
        let innermost = ctx.level as usize + ctx.nesting as usize - 1;
        let count = self.repetitions(ctx, level, indices)?;
        indices.resize(level + 1, 0);
        for i in 0..count {
            indices[level] = i;
            if level == innermost {
                let value =
                    self.expand_impl(cx, ctx.subtemplate, ctx.env, indices, ctx.inside_quote)?;
                out.push(value);
            } else {
                self.expand_level(cx, ctx, level + 1, indices, out)?;
            }
        }
        Ok(())
    }

    /// How often the ellipsis at `level` repeats, at the place `indices` name
    /// in the levels around it.
    ///
    /// The variables that are under this many ellipses in the pattern say so,
    /// and have to agree. One that is under fewer is the same in every
    /// repetition.
    fn repetitions(
        &self,
        ctx: &EllipsisContext<'_, 'gc>,
        level: usize,
        indices: &[usize],
    ) -> Result<usize, ExpandError> {
        let mut agreed = None;
        for &var in ctx.vars.iter().filter(|var| var.level() >= level) {
            let count = self.branch_length(ctx.env, var, level, indices)?;
            match agreed {
                None => agreed = Some(count),
                Some(expected) if expected != count => {
                    return Err(ExpandError::InconsistentRepetition {
                        expected,
                        actual: count,
                    });
                }
                Some(_) => {}
            }
        }
        // The compiler refuses a template with more ellipses than each of its
        // variables has (`compile_ellipsis_template`).
        agreed.ok_or_else(|| ExpandError::InvalidTemplate {
            message: "no pattern variable says how often an ellipsis repeats".to_string(),
        })
    }

    /// How many values `pvref` has at `level`, at the place `indices` name in
    /// the levels around it.
    fn branch_length(
        &self,
        env: &MatchEnv<'gc>,
        pvref: PVRef,
        level: usize,
        indices: &[usize],
    ) -> Result<usize, ExpandError> {
        let undefined = || ExpandError::UndefinedVariable {
            pvref: format!("{:?}", pvref),
        };
        let mut current = env.get_raw(pvref).ok_or_else(undefined)?;
        for depth in 1..=level {
            let MatchValue::Branch(branch) = current else {
                return Err(ExpandError::LevelMismatch {
                    pvref: format!("{:?}", pvref),
                    template_level: level,
                    actual_level: depth - 1,
                });
            };
            let items = env.branches().get(branch).ok_or_else(undefined)?;
            if depth == level {
                return Ok(items.len());
            }
            let index = *indices.get(depth).ok_or_else(undefined)?;
            current = *items.get(index).ok_or_else(undefined)?;
        }
        Err(undefined())
    }
}
