//! Compatibility facade for the historical tree-walker pipeline.
//!
//! New hosts should depend on `patina-interpreter` and explicitly select
//! `VmInterpreter` (recommended) or `TreeWalkInterpreter`. What is left here
//! is names: the `Pipeline` trait and its error type, at their old paths, for
//! a host that implements the trait itself. The adapter that implemented it,
//! `StandardPipeline`, went at stage 5e of the collector's redesign (#1057).
// No unsafe code here: unsafe heap access is confined to `patina-core`, `patina-vm` and
// `patina-tree-walker` (`PRD/GC_PRD.md` §11.3, #698).
#![forbid(unsafe_code)]

pub mod error;
pub mod pipeline;

pub use error::{PipelineError, PipelineResult};
pub use pipeline::{EvaluationStrategy, Pipeline};
