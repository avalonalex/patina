//! What a form that an error abandoned has to report.
//!
//! An error that no handler takes ends the top-level form it was raised in, and
//! the form's extents are left as any jump out of them leaves them: the `after`
//! thunk of each open `dynamic-wind` runs, innermost first, before the next form
//! does (#776). So a `parameterize` is undone, and a redirected port put back.
//! Both backends keep to these rules:
//!
//! - Each thunk runs under the handlers of its own `dynamic-wind` call. The
//!   form's frames are gone, and its prompts with them, so a thunk cannot abort
//!   to one.
//! - An error that a thunk raises and nothing handles ends that thunk. It is
//!   reported with the first, and the thunks further out still run.
//! - A thunk that invokes a continuation is followed there, as when a jump runs
//!   it: what it resumes runs to the end of its form. The first error is reported
//!   then all the same.
//! - An `exit` in a thunk leaves the extents that are left, and the process ends
//!   once the error has been reported ([`crate::exit_status`]).
//! - An interrupt is an error like any other, except that a second one stops all
//!   of this, so that a program whose thunks never end can be stopped.
//! - A panic, a host's primitive's nearly always, ends the form in the same way, and
//!   goes on to the host once the extents are left (#1459). No handler is offered
//!   it, and the host gets it whatever errors came before or after. A second panic
//!   stops all of this: the thunks that are left do not run.

use crate::{Diagnostic, DiagnosticKind, HasDiagnostic};
use patina_core::error::HasSourceLocation;

/// The errors kept in full after the first. The rest are counted.
const KEPT: usize = 8;

/// The error that abandoned a form, and those raised since.
pub struct AbandonedForm<E> {
    error: E,
    later: Vec<String>,
    /// How many of `later`'s errors were not kept.
    more: usize,
    interrupts: usize,
}

impl<E: HasDiagnostic + HasSourceLocation + std::fmt::Display> AbandonedForm<E> {
    /// Record `error`, which nothing handled: the one that abandons the form, or
    /// a later one.
    pub fn record(form: &mut Option<Self>, error: E) -> &mut Self {
        let interrupts = usize::from(error.diagnostic().kind == DiagnosticKind::Interrupt);
        match form {
            Some(form) => {
                form.interrupts += interrupts;
                if form.later.len() < KEPT {
                    let message = error.message_without_location();
                    form.later.push(match error.source_location() {
                        Some(location) => format!("{message}\n  at {location}"),
                        None => message,
                    });
                } else {
                    form.more += 1;
                }
                form
            }
            None => form.insert(Self {
                error,
                later: Vec::new(),
                more: 0,
                interrupts,
            }),
        }
    }

    /// Whether the program has been interrupted twice, and is to run no more
    /// thunks.
    pub fn stopped(&self) -> bool {
        self.interrupts > 1
    }

    /// The first error, and, where there were others, its diagnostic with them.
    /// The kind is an interrupt's if any was one, which is what ends a program
    /// ([`crate::exit_status::note_if_interrupt`]).
    pub fn into_report(mut self) -> (E, Option<Diagnostic>) {
        if self.later.is_empty() {
            return (self.error, None);
        }
        if self.more > 0 {
            self.later.push(format!("and {} more", self.more));
        }
        let mut diagnostic = self.error.diagnostic();
        if self.interrupts > 0 {
            diagnostic.kind = DiagnosticKind::Interrupt;
        }
        diagnostic.while_leaving = self.later;
        (self.error, Some(diagnostic))
    }
}

/// How the errors raised while a form was left are shown, below the one that
/// abandoned it: a line for each, starting with the line break.
pub fn show_while_leaving(errors: &[String]) -> String {
    errors
        .iter()
        .map(|error| format!("\nand while the form was left: {error}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EvalError;

    fn recorded(errors: impl IntoIterator<Item = EvalError>) -> AbandonedForm<EvalError> {
        let mut form = None;
        for error in errors {
            AbandonedForm::record(&mut form, error);
        }
        form.expect("an error")
    }

    fn unbound(name: impl ToString) -> EvalError {
        EvalError::UndefinedVariable(name.to_string())
    }

    #[test]
    fn one_error_is_reported_as_it_is() {
        let (error, diagnostic) = recorded([unbound("x")]).into_report();
        assert!(error.to_string().contains('x'));
        assert!(diagnostic.is_none());
    }

    #[test]
    fn later_errors_are_kept_in_order_and_then_counted() {
        let (error, diagnostic) = recorded((0..12).map(|n| unbound(format!("v{n}")))).into_report();
        assert!(error.to_string().contains("v0"));
        let later = diagnostic.expect("later errors").while_leaving;
        assert_eq!(later.len(), KEPT + 1);
        assert!(later[0].contains("v1"), "{later:?}");
        assert!(later[KEPT - 1].contains("v8"), "{later:?}");
        assert_eq!(later[KEPT], "and 3 more");
    }

    /// The first interrupt is an error like any other, and gives the report its
    /// kind wherever it came. The second stops the thunks.
    #[test]
    fn a_second_interrupt_stops() {
        let mut form = recorded([unbound("x"), EvalError::Interrupt]);
        assert!(!form.stopped());
        let mut both = Some(form);
        assert!(AbandonedForm::record(&mut both, EvalError::Interrupt).stopped());
        form = both.expect("it was put there");
        let (_, diagnostic) = form.into_report();
        assert_eq!(
            diagnostic.expect("later errors").kind,
            DiagnosticKind::Interrupt
        );
    }
}
