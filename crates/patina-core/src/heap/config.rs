//! What a host sets of an interpreter's memory before it is built (#907):
//! moved to `patina-gc` with the collector's contract (5a.3, #1053), and
//! re-exported here and at the crate root, the paths it was promised at.

pub use patina_gc::config::{
    HEAP_MAX_VAR, HeapConfig, HeapPolicy, STACK_MAX_VAR, SizeError, parse_size,
};
