//! Legacy tree-walker adapter over the common interpreter.
#![allow(deprecated)]

use super::{EvaluationStrategy, Pipeline, PipelineError, PipelineResult};
use crate::{Environment, Evaluator, OwnedEnvironment, TaggedValue, TreeWalkInterpreter};
use std::rc::Rc;

/// Compatibility adapter for the historical tree-walker pipeline.
///
/// Its supplied environments must use the evaluator's heap. New hosts should
/// use `VmInterpreter` or `TreeWalkInterpreter` for typed, source-aware errors.
#[deprecated(
    note = "use VmInterpreter or TreeWalkInterpreter; this adapter always uses the tree-walker"
)]
pub struct StandardPipeline {
    interpreter: TreeWalkInterpreter,
}

impl StandardPipeline {
    pub fn new() -> Self {
        Self {
            interpreter: TreeWalkInterpreter::new_tree_walker(),
        }
    }

    pub fn with_evaluator(evaluator: Evaluator) -> Self {
        Self {
            interpreter: TreeWalkInterpreter::from_evaluator(evaluator),
        }
    }

    pub fn evaluator(&self) -> &Evaluator {
        self.interpreter.evaluator()
    }

    /// Have the heap trace `env`, which the caller holds by its own `Rc`, for
    /// as long as anything holds it: nothing else roots an environment a host
    /// built between calls (#620). Then hold it for the call, through the
    /// deprecated holder, since a host's environment here is in practice a
    /// frame, which the tree-walker evaluates by name (#839). An environment
    /// of another heap, which this adapter never supported, is refused.
    fn hold(&self, env: &Rc<Environment>) -> PipelineResult<OwnedEnvironment> {
        let heap = patina_runtime::Backend::heap(self.interpreter.backend()).borrow();
        if env.heap_id() != heap.id() {
            return Err(PipelineError::Configuration(
                "an environment of another heap".to_string(),
            ));
        }
        heap.track_environment(env);
        Ok(heap.hold_environment(Rc::clone(env)))
    }
}

impl Default for StandardPipeline {
    fn default() -> Self {
        Self::new()
    }
}

impl Pipeline for StandardPipeline {
    #[expect(
        clippy::disallowed_methods,
        reason = "[may-collect][rooted] the deprecated adapter over \
                  `Interpreter::eval_str_in_env`: holds the environment's handle, which roots it \
                  through the call, and nothing else"
    )]
    fn eval(&self, code: &str, env: &Rc<Environment>) -> PipelineResult<TaggedValue> {
        let env = self.hold(env)?;
        self.interpreter
            .eval_str_in_env(code, "<eval>", &env)
            .0
            .map(|value| self.interpreter.raw_value(&value))
            .map_err(Into::into)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "[may-collect][rooted] the deprecated adapter over \
                  `Interpreter::eval_program_in_env`: holds the environment's handle, which roots \
                  it through the call, and nothing else"
    )]
    fn eval_program(&self, code: &str, env: &Rc<Environment>) -> PipelineResult<TaggedValue> {
        let env = self.hold(env)?;
        self.interpreter
            .eval_program_in_env(code, "<eval>", &mut false, &env)
            .0
            .map(|value| self.interpreter.raw_value(&value))
            .map_err(Into::into)
    }

    fn strategy(&self) -> EvaluationStrategy {
        EvaluationStrategy::CoreExpr
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "[test] unit tests evaluate through the pipeline from outside any loop, as an \
              embedder does, and none reads a value from one evaluation after another (#605's \
              shape)"
)]
mod tests {
    use super::*;

    #[test]
    fn spliced_import_supplies_syntax_before_later_forms_expand() {
        let pipeline = StandardPipeline::new();
        let env = pipeline.evaluator().global_env.clone();
        let result = pipeline
            .eval_program(
                "(begin (import (srfi 8)) (receive (a b) (values 1 2) (+ a b)))",
                &env,
            )
            .unwrap();
        assert_eq!(result.as_fixnum(), Some(3));
    }

    #[test]
    fn test_basic_evaluation() {
        let pipeline = StandardPipeline::new();
        let env = pipeline.evaluator().global_env.clone();

        let result = pipeline.eval("(+ 1 2 3)", &env).unwrap();
        assert_eq!(result.as_fixnum(), Some(6));
    }

    #[test]
    fn test_program_evaluation() {
        let pipeline = StandardPipeline::new();
        let env = pipeline.evaluator().global_env.clone();

        let code = r#"
            (define x 10)
            (define y 20)
            (+ x y)
        "#;

        let result = pipeline.eval_program(code, &env).unwrap();
        assert_eq!(result.as_fixnum(), Some(30));
    }

    #[test]
    fn test_macro_expansion() {
        let pipeline = StandardPipeline::new();
        let env = pipeline.evaluator().global_env.clone();

        // Test that macros work (expanded by evaluator)
        let result = pipeline.eval("(or #f #t)", &env).unwrap();
        assert_eq!(result, TaggedValue::TRUE);
    }
}
