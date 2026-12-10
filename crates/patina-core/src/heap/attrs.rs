//! `GcAttrs`, what a heap's collector asks of the code that runs against it
//! (#699): moved to `patina-gc` with the collector's contract (5a.3, #1053),
//! and re-exported here and at the crate root, the paths it was promised
//! at.

pub use patina_gc::attrs::{
    AllocAttrs, BarrierCall, BarrierKind, GcAttrs, PollKind, Publication, WatermarkKind,
};
