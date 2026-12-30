//! Error types for the VM compiler and runtime.

use patina_core::core_expr::Symbol;
use patina_core::error::SourceLocation;
use thiserror::Error;

/// Errors produced during bytecode compilation (the 5-pass pipeline).
#[derive(Debug, Error)]
pub enum CompileError {
    #[error("unbound variable: `{}`", patina_core::escape_invisible(name))]
    UnboundVariable { name: Symbol },

    #[error("invalid syntax at {location}: {message}")]
    InvalidSyntax {
        message: String,
        location: SourceLocation,
    },

    /// A procedure's code, or a top-level form's, needs more registers than
    /// a frame can have (#1412): a call with that many operands does, or that
    /// many local variables in scope at once.
    #[error("a procedure needs more than 65535 registers")]
    TooManyRegisters,

    #[error("internal compiler error: {0}")]
    Internal(String),
}

/// Errors produced during VM execution.
#[derive(Debug, Error)]
pub enum VmError {
    /// Reporting metadata only; the inner error still determines catchability
    /// and the Scheme condition delivered to an exception handler.
    ///
    /// What else the diagnostic holds, the errors raised as the form was left
    /// (#776), is shown by the backend's error, which is made of this one's text.
    #[error("{error}")]
    WithDiagnostic {
        error: Box<VmError>,
        diagnostic: Box<patina_runtime::Diagnostic>,
    },

    #[error("unbound variable: `{}`", patina_core::escape_invisible(name))]
    UnboundVariable { name: Symbol },

    #[error("wrong number of arguments: expected {expected}, got {got}")]
    ArityMismatch { expected: String, got: usize },

    #[error("type error: {message}")]
    TypeError { message: String },

    #[error("no matching prompt tag for abort")]
    NoMatchingPrompt,

    #[error("divide by zero")]
    DivideByZero,

    /// The stack reached its soft limit, 1 MiB under its cap (#907,
    /// `PRD/GC_PRD.md` §11.1): raised at the frame entry that crossed it, or
    /// at a continuation's re-entry that would not fit under the cap, as a
    /// non-continuable `&stack-exhausted`, an error object, with the last
    /// MiB left for its handler. Uncaught, it is an uncaught error like any
    /// other. `cap` is the cap in bytes.
    #[error(
        "stack exhausted: the stack reached its limit, 1 MiB under its cap of {cap} bytes \
         (--stack-max or PATINA_STACK_MAX raises the cap)"
    )]
    StackExhausted { cap: u64 },

    /// A handler for `&stack-exhausted` ran past the cap itself: the hard
    /// cap. Not catchable: the form is abandoned by the path an uncaught
    /// error takes, with no handler run (the owner's ruling on Q6, 2026-11-24,
    /// on #782).
    #[error(
        "stack exhausted: a handler for the first exhaustion ran out of room in the last MiB \
         under the cap of {cap} bytes, and the form was abandoned"
    )]
    StackOverflow { cap: u64 },

    #[error("compile error: {0}")]
    Compile(#[from] CompileError),

    #[error("runtime error: {message}")]
    Runtime { message: String },

    /// A primitive's error, kept whole so that the condition it raises is
    /// the one the tree-walker raises for it: the kind from its variant, the
    /// message without a display prefix (#744). Displayed as `Runtime` was,
    /// and boxed, so that `VmError`, which every instruction's `Result`
    /// carries, stays its size.
    #[error("runtime error: {0}")]
    Primitive(Box<patina_primitives::EvalError>),

    /// A Scheme exception that wasn't caught by any handler.
    #[error("unhandled exception: {message}")]
    SchemeException { message: String },

    /// A posted interrupt, Ctrl-C's (#701): raised at a poll as a
    /// non-continuable `&interrupt`, which is not an error object, and this
    /// once nothing handles it. A script that ends on one exits with 130.
    #[error("interrupted")]
    Interrupt,

    /// A continuation was invoked and the frames it restored are not the ones
    /// the current Rust call chain was running. Never reaches a user: the
    /// value the continuation carries is parked on `VmState::pending_escape`
    /// and the dispatch loop that owns the resumed frame consumes both.
    ///
    /// Its own variant, and deliberately non-catchable, so that neither a
    /// `guard` nor a `?` on the way out can mistake an unwind for a program
    /// error. See `VmState::pending_escape`.
    #[error("continuation escaped past a synchronous boundary")]
    ContinuationEscape,

    /// Wraps an inner error with a source location for error reporting.
    #[error("{error}")]
    WithLocation {
        #[source]
        error: Box<VmError>,
        location: SourceLocation,
    },
}

/// The message the VM refuses a frame with, naming the kind
/// [`Environment::frame_kind`](patina_core::environment::Environment::frame_kind)
/// answers: the VM evaluates only in a namespace (#835). The runtime's
/// `compile_for_eval` refuses with it (#853); a handle, which the backend's
/// top level evaluates in, holds no frame.
#[cold]
#[inline(never)]
pub(crate) fn frame_refusal(kind: &str) -> String {
    format!(
        "the VM evaluates only in a namespace, and was given a {kind}: a host evaluates in the \
         environment `Interpreter::new_environment` answers (#835)"
    )
}

impl VmError {
    pub fn with_diagnostic(self, diagnostic: patina_runtime::Diagnostic) -> Self {
        Self::WithDiagnostic {
            error: Box::new(self),
            diagnostic: Box::new(diagnostic),
        }
    }

    /// Wrap this error with a source location.
    pub fn at(self, loc: SourceLocation) -> Self {
        if self.source_location().is_some() {
            return self;
        }
        VmError::WithLocation {
            error: Box::new(self),
            location: loc,
        }
    }

    /// Wrap this error with a source location if one is available.
    pub fn at_opt(self, loc: Option<SourceLocation>) -> Self {
        match loc {
            Some(loc) => self.at(loc),
            None => self,
        }
    }

    /// Return the source location attached to this error, if any.
    pub fn source_location(&self) -> Option<&SourceLocation> {
        match self {
            VmError::WithLocation { location, .. } => Some(location),
            VmError::WithDiagnostic { error, .. } => error.source_location(),
            _ => None,
        }
    }

    /// Get the innermost error, stripping any location wrappers.
    pub fn inner(&self) -> &VmError {
        match self {
            VmError::WithLocation { error, .. } | VmError::WithDiagnostic { error, .. } => {
                error.inner()
            }
            other => other,
        }
    }
}

impl patina_core::error::HasSourceLocation for VmError {
    fn source_location(&self) -> Option<&SourceLocation> {
        self.source_location()
    }
}

impl patina_runtime::HasDiagnostic for CompileError {
    fn diagnostic(&self) -> patina_runtime::Diagnostic {
        use patina_runtime::{Diagnostic, DiagnosticKind as K};
        let mut d = Diagnostic::new(K::Runtime, self.to_string());
        match self {
            Self::UnboundVariable { name } => {
                d.kind = K::UnboundIdentifier;
                d.identifier = Some(name.to_string());
            }
            Self::InvalidSyntax { .. } => d.kind = K::Syntax,
            _ => {}
        }
        d
    }
}

impl patina_runtime::HasDiagnostic for VmError {
    fn diagnostic(&self) -> patina_runtime::Diagnostic {
        use patina_runtime::{Diagnostic, DiagnosticKind as K};
        match self {
            Self::WithDiagnostic { diagnostic, .. } => (**diagnostic).clone(),
            Self::WithLocation { error, .. } => error.diagnostic(),
            Self::Compile(error) => error.diagnostic(),
            Self::UnboundVariable { name } => {
                let mut d = Diagnostic::new(K::UnboundIdentifier, self.to_string());
                d.identifier = Some(name.to_string());
                d
            }
            Self::Interrupt => Diagnostic::new(K::Interrupt, self.to_string()),
            _ => Diagnostic::new(K::Runtime, self.to_string()),
        }
    }
}
