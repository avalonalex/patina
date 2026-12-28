//! Patina Core - Foundation types for Patina Scheme interpreter
//!
//! This crate provides the foundational data types shared across all Patina components:
//! - `TaggedValue`: Compact NaN-boxed value representation (8 bytes)
//! - `Heap`: the heap's objects, in the collector's blocks, and its tables
//! - `Environment`: Lexical environment for variable bindings
//! - `CoreExpr`: Core intermediate representation for evaluation
//! - `ScopeId`, `ScopeSet`: Scope tracking for macro hygiene
//! - `PVRef`, `MatchEnv`: Pattern variable references for macro expansion
//! - `Library`: R7RS library representation
//! - `CompiledMacro`: Compiled syntax-rules macros
//! - `ErrorKind`, `ErrorDetail`: Unified error handling
//!
//! By placing these types in a foundation crate, we avoid circular dependencies
//! and enable type-safe representations (no `dyn Any` needed).
#![expect(
    clippy::disallowed_macros,
    reason = "the crate's `thread_local!` statics, per thread and none a heap value: \
              `cont_value::EMPTY_CONT_ENV`, the shared empty node; `port`'s `STDIN_INPUT` \
              and `STDIN_CARRY`, standard input's state, shared on purpose by every port that \
              reads the one standard input (per thread, so a \
              second thread would keep a read-ahead of its own, C9); `heap::port_table`'s \
              `PORT_TABLES`, every heap's `PortTable` on the thread and the open file output ports \
              a table let go of that a host still holds, held weakly, for exit to write out the \
              file ports left open (per thread until stage 9, an exception to `PRD/GC_PRD.md` \
              §18.2 rule 1, #786); `scope::SCOPE_ORIGINS` and `scope_trace::PHASE`, debugging \
              aids; `walk::STACK_FLOOR`, where the walks of code must move to a new stack segment \
              (#617); with the `gc-census` feature, `census`'s `ON_PRIMARY_THREAD`, a flag, \
              and `UNCOUNTED`, a depth (#1058); and, \
              with the `test-support` feature, `test_switches`' `SKIP_LINK_ENTRIES`, a positive \
              control's switch (#836, #943). \
              Clippy takes this lint only at a crate root, so a new `thread_local!` in the crate \
              goes on this list, which a test in `reentry_lint_control.rs` holds to the crate's \
              sources (#622)"
)]
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        reason = "the core's unit tests build environments with `Environment::child_frame` and \
                  evaluate nothing; the core's own code is linted like any crate's (#622)"
    )
)]

// Linux and macOS only (the owner's ruling D2 of 2026-12-19 on #1054): the
// heap reserves its address space with `mmap` and commits and protects its
// blocks with `mprotect` (`heap/reservation.rs`; patina-gc's `vm`), which
// have no non-unix implementation, and CI builds neither Windows nor any
// other non-unix target. Miri, on a unix host, reserves through an
// allocation (`VecBacked`) instead.
#[cfg(not(unix))]
compile_error!(
    "patina supports Linux and macOS only: the heap's reservation of address space needs mmap \
     (#1054's D2)"
);

// `#[derive(Trace)]` names the trait it implements `::patina_core::Trace`,
// which resolves inside this crate too through this alias (#686).
extern crate self as patina_core;

mod binding_record;
pub mod census;
pub mod compiled_macro;
pub mod cont_value;
pub mod continuation;
pub mod core_expr;
pub mod core_syntax;
pub mod cps_expr;
pub mod debug_format;
pub mod environment;
pub mod error;
pub mod features;
pub mod heap;
pub mod instance;
mod introduced;
pub mod library;
pub mod link_table;
pub mod literal_pool;
pub mod macro_debug;
pub mod namespace_view;
pub mod numeric;
mod placeholder_store;
pub mod port;
pub mod procedure;
pub mod pvref;
pub mod scope;
mod scope_index;
pub mod scope_resolve;
pub mod scope_trace;
pub mod source_document;
pub mod source_map;
pub mod tagged_value;
pub mod test_switches;
pub mod thread;
pub mod value;
mod value_slot;
pub mod vfs;
pub mod walk;

// Re-export main types for convenience
pub use binding_record::{BindingCell, BindingLink, Carried, CarriedRelink, Linkable};
pub use compiled_macro::{CompiledMacro, CompiledRule, Identifier, LiteralId, Pattern, Template};
pub use continuation::{
    CpsContinuation, DynamicWindRecord, WindRecord, next_dynamic_wind_id, next_prompt_id,
};
pub use core_expr::{
    CoreExpr, CoreExprKind, Formals, LambdaBody, QuasiConstructor, QuasiTemplate, ScopedParam,
    Symbol,
};
pub use core_syntax::{ALL_CORE_FORMS, CoreForm};
pub use cps_expr::{CpsExpr, CpsExprKind, CpsParam, CpsPrimitive};
pub use environment::{
    BindingLocation, Environment, IntroducedDefinition, IntroducedRecord, RelinkTarget,
    ScopedBinding, ScopedSetError,
};
pub use error::{ErrorDetail, ErrorKind, ExceptionKind, ExceptionObject, SourceLocation};
pub use heap::PromiseState;
pub use heap::cx::{
    CellValue, Chars, ClosureFree, ConvertedParamValue, Cx, Elements, Fresh, MachinePromiseBox,
    MachineVectorElem, PairCar, PairCdr, ParamValue, PromiseBox, PromiseView, RecordField,
    RelinkedName, ScopeAddition, Slot, VectorElem,
};
pub use instance::{CurrentPort, Instance};
pub use library::Library;
pub use link_table::{Assignee, LinkIdx, LinkTable};
pub use literal_pool::{Link, LinkKind, Lit, LiteralPool};
pub use namespace_view::NamespaceView;
pub use port::{Port, PortData, PortDirection, PortKind, StdioKind, StringPortData};
pub use procedure::{Arity, Procedure};
pub use pvref::{MatchEnv, MatchValue, PVRef};
pub use scope::{ScopeId, ScopeSet};
pub use source_map::SourceMap;
pub use value_slot::ValueSlot;

// TaggedValue and heap types for compact value representation
pub use debug_format::{
    escape_invisible, format_tagged, format_tagged_brief, format_tagged_with_scopes,
};
// The collector itself — core's `MajorGc`, its driver of
// `patina_gc::MarkRegion`, `Heap::sweep`, `GcController::collect` — is
// crate-private (#624): code outside this crate collects only through
// `GcController::safe_point` and `GcController::collect_at_call`, each with
// the carrier's `GcDriver`. `patina-gc`'s public `Collector<M>` changes
// nothing here: a collector collects a heap only when that heap's owner
// calls it, and core calls its own only from `GcController::collect`
// (D18 on #1053).
pub use heap::block_code::{CODE_COUNT, CODE_ENTRY, CODE_SHAPE};
pub use heap::gc::{
    AssertNoGc, AssertNoGcCount, AtCall, CollectKind, DynSlotVisitor, GcController, GcDeferGuard,
    GcDriver, GcMode, GcSlotVisitor, GcStats, NoGcScope, RootPass, RootProvider, RootSet,
    RootToken, SlotVisitor,
};
pub use heap::{
    COUNTS_OBJECTS, CheckCell, ExpansionStamp, GC_CHECK, Heap, HeapCell, HeapRef, SharedHeap,
    SpineEnd, TreeWalks, VmCodeParts, WeakHeap, WeakRoots,
    attrs::{AllocAttrs, BarrierCall, BarrierKind, GcAttrs, PollKind, Publication, WatermarkKind},
    config::HeapConfig,
    handles::{Owned, OwnedEnvironment},
    interrupt::InterruptHandle,
    limit::{HeapFull, Room, Stretch},
    mutator::{Carrier, Mutator, MutatorOffsets, event},
    new_shared_heap, new_shared_heap_with,
    table::HeapTable,
    trace::{Trace, TraceThroughRc},
};
// SIGINT's forwarding to an interrupt handle (#701), on Unix.
#[cfg(unix)]
pub use heap::interrupt::SigintForwarding;
// The derive, beside the trait it implements: one `use patina_core::Trace`
// brings both, as serde's `Serialize` does.
pub use patina_trace_derive::Trace;
// The collector's word, slot and address, which a `SlotVisitor` takes
// (5a.3, #1053), for the crates that implement one and have no patina-gc
// dependency (the VM).
pub use patina_gc::{Address, HeapSlot, Word};
// Core's object model, which a visitor of the contract is generic over
// (`unsafe impl GcSlotVisitor<CoreModel>`, 5a.3, #1053).
pub use heap::layouts::CoreModel;
pub use tagged_value::TaggedValue;
pub use thread::ThreadId;
pub use value::Value;
pub use vfs::{FileSystem, MemoryFs, NativeFs, OverlayFs};

#[cfg(test)]
pub use scope::reset_scope_counter;
