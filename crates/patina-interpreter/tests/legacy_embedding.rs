//! What the historical convenience API got wrong (#595), held on the
//! interpreters that replaced it, and the historical error type, which a
//! host that implements `Pipeline` still converts to. The adapters went at
//! stage 5e (#1057).
#![cfg(feature = "legacy-pipeline")]
#![allow(
    clippy::disallowed_methods,
    reason = "a test crate: it evaluates through `Interpreter::eval_*` as an embedder does, so it \
              allows the re-entry rule (#622) once, as the test crates do in their Cargo.toml"
)]

use patina_interpreter::{Backend, Interpreter, PipelineError, TreeWalkInterpreter};

fn answer<B: Backend>(interp: &Interpreter<B>, program: &str) -> String {
    interp.display_tagged(&interp.eval_program_owned(program).unwrap())
}

fn corrected<B: Backend>(interp: Interpreter<B>) {
    for input in ["42 (+ 1", "42 #(1", "42 #u8(1", "42 '", "42 #;"] {
        assert!(interp.eval_str_owned(input).is_err(), "{input}");
    }
    let unspecified = answer(&interp, "(if #f #f)");
    for input in ["", "; comment\n", "#;(ignored)"] {
        assert_eq!(answer(&interp, input), unspecified, "{input}");
    }
    let source = "(define-library (embedding example)
        (export answer) (import (scheme base)) (begin (define answer 42)))
        (import (embedding example)) answer";
    assert_eq!(answer(&interp, source), "42");
    // A program's complete forms run before its read error; a single
    // expression is read whole before it runs.
    assert!(
        interp
            .eval_program_owned("(define ran-before-error 42) (")
            .is_err()
    );
    assert_eq!(answer(&interp, "ran-before-error"), "42");
    assert!(
        interp
            .eval_str_owned("(define should-not-run 42) (")
            .is_err()
    );
    assert!(interp.lookup("should-not-run").is_none());
}

#[test]
fn the_convenience_api_s_three_defects_stay_corrected() {
    corrected(TreeWalkInterpreter::new_tree_walker());
    #[cfg(feature = "vm")]
    corrected(patina_interpreter::VmInterpreter::new_vm());
}

#[test]
fn an_interpreter_s_error_converts_to_its_historical_category() {
    let interp = TreeWalkInterpreter::new_tree_walker();
    let error =
        |program: &str| PipelineError::from(interp.eval_program_owned(program).unwrap_err());
    let malformed_macro = "(define-syntax one (syntax-rules () ((_ x) x))) (one 1 2)";
    assert!(matches!(
        error(malformed_macro),
        PipelineError::Desugaring(_)
    ));
    assert!(matches!(error("missing"), PipelineError::Evaluation(_)));
    assert!(matches!(error("("), PipelineError::Frontend(_)));
}
