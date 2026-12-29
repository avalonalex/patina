//! Macro expansion system for Patina Scheme
//!
//! This crate provides the macro expansion infrastructure for Patina, including:
//! - R7RS `syntax-rules` macro system
//! - Hygienic macro expansion using Racket-style scope sets
//! - Pattern matching and template expansion
//! - Separate macro environment (decoupled from runtime)
//!
//! The macro system is based on PVREF (Pattern Variable Reference) encoding
//! for efficient O(1) variable lookup, inspired by Gauche Scheme's implementation.
//!
//! Hygiene is implemented using Racket's scope sets algorithm (based on
//! "Binding as Sets of Scopes" by Matthew Flatt, 2016), using flip-scope
//! operations to distinguish use-site vs introduced identifiers.
#![expect(
    clippy::disallowed_macros,
    reason = "the crate's one `thread_local!`, `tracer::TRACER`, the macro expansion tracer: names \
              and rendered forms, no heap value. Clippy takes this lint only at a crate root, so a \
              new `thread_local!` in the crate goes on this list, which a test in \
              `reentry_lint_control.rs` holds to the crate's sources (#622)"
)]
// No unsafe code here: unsafe heap access is confined to `patina-core`, `patina-vm` and
// `patina-tree-walker` (`PRD/GC_PRD.md` §11.3, #698).
#![forbid(unsafe_code)]

pub mod error;
pub mod macro_expander;
pub mod tracer;

// Re-export main types at crate level
pub use error::{ExpansionStep, MacroError};
pub use macro_expander::{
    CompiledMacro, CompiledRule, Compiler, ExpandError, Expander, Identifier, IdentifierKey,
    MacroExpansion, MatchError, Matcher, ParsedSyntaxRules, Pattern, RelinkedNames,
    SameIdentifiers, Site, SyntaxRulesParseError, Template, TestExpander, add_scope_to_bound_names,
    add_scope_to_identifiers, add_scope_to_scoped_identifiers, expand_macro_with_scope,
    parse_syntax_rules,
};
pub use tracer::MacroTracer;
