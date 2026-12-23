//! The collector's crate (GC stage 5a, #1053; `PRD/GC_PRD.md` §11, §14).
//!
//! It sits below `patina-core` and names nothing above it: core depends on
//! this crate, and a backend reaches it through core. Stage 5a builds it up
//! in steps. So far it holds the representation's words and slots, the host
//! payload id, the reservation of address space, the layout table, the
//! metadata byte, the blocks, the contract's types, the marker and the
//! collector's type:
//!
//! - [`Word`]: a heap word's bits, and [`Address`], the byte address a block
//!   reference names once stage 5b makes words addresses;
//! - [`HeapSlot`]: one word of the heap as a cell, the slot a root provider
//!   reports and the funnel writes;
//! - [`HostId`] and its [`Generation`], which core's host payload table
//!   keys its entries by;
//! - [`Reservation`], a range of address space that never moves, which the
//!   VM's register stack lives in, and each heap holds one of, placed
//!   ([`Reservation::placed`]), over a [`VirtualMemory`]: the system's
//!   mappings ([`vm::Mmap`]), or one allocation ([`vm::VecBacked`]);
//! - [`LayoutTable`], the layouts of a heap's kinds of object, checked as it
//!   is made, which an [`ObjectModel`] names, and [`declare_layouts!`],
//!   which declares both from Rust structures (5a.4);
//! - `test_model::TestModel`, the model the collector's own tests run on,
//!   for this crate's tests and the `test-model` feature (5a.4);
//! - [`MetaByte`], one granule's metadata byte, with its eight bits named in
//!   [`meta`] (5a.5);
//! - the carve of a heap's reservation into metadata, a block table and
//!   blocks, the pool that hands blocks out, and the small-object space
//!   that allocates in them ([`space`], 5a.5);
//! - [`HeapConfig`], what a host sets before a heap is built, with the
//!   [`budget`] its limits are fitted to; [`GcStats`], what a collection
//!   reports; [`Mutator`], one carrier's words at the offsets a JIT reads,
//!   with the [`event`] bits a poll services; and [`GcAttrs`], what the
//!   collector asks of the code that runs against it (5a.3). Core
//!   re-exports each at the path it had there, and keeps the carrier that
//!   holds the `Mutator`, with the balance protocol over its Rust-only
//!   words;
//! - the visitor contract ([`visit`], 5a.3): [`SlotVisitor`], what a root
//!   provider and a trace report their values to, an unsafe trait generic
//!   over the [`ObjectModel`], and [`WalkState`], the walk state every
//!   visitor over a model answers, which the model names with the heap its
//!   visitors lend ([`ObjectModel::Walks`], [`ObjectModel::Heap`]); and the
//!   provider contract: [`RootProvider`], what owns the values a collection
//!   starts from, an unsafe trait as well, with the [`RootPass`] it reports
//!   for. Core names the visitor through an alias for its model, and roots a
//!   crate that forbids unsafe code through an adapter of its own
//!   (`patina_core::WeakRoots`);
//! - [`RootSet`], the providers registered with a heap, each until its
//!   [`RootToken`] drops ([`roots`], 5a.3), and [`HeapTable`], the one
//!   wrapper every table a heap keeps in Rust takes ([`table`], 5a.3), the
//!   root set's and core's own. Core names the set and the token through
//!   aliases for its model, and re-exports the table at its old path;
//! - the collector contract ([`collector`], 5a.3): [`Collector`], an
//!   unsafe trait generic over the model, whose methods take `&self`
//!   but `collect`, which only the embedder's driver reaches; what
//!   `collect` is lent: the carriers ([`MutatorSet`], which yields each
//!   [`Mutator`] by shared reference), the roots ([`Roots`]: the
//!   providers the driver lends and the registered ones), the walk state
//!   and the [`WeakRegistry`]; the [`CollectionKind`] (core's
//!   `CollectKind`); pins ([`PinToken`] over a [`PinTable`], [`pin`]); and
//!   the placeholders [`AllocKind`] and [`Oom`]; and [`HeapError`], what
//!   making a collector answers where it fails. Nothing
//!   implements `Collector` outside a test before 5a.8;
//! - the marker (`space::marker`, 5a.6): marks before it pushes, holds its
//!   stack to a cap, and rescans by start bytes the blocks whose objects it
//!   set aside, counting into [`MarkCounts`]; and [`MarkRegion`], the
//!   production collector's type, with an inherent major in §9.9's
//!   [`EpilogueStep`] order reporting [`MarkStats`], which only tests
//!   instantiate before 5a.12c; since 5a.7 the marker resolves ephemerons
//!   by key, breaking the dead ones to [`BWP`], and traces host payloads
//!   in the same fixpoint through the embedder's table, which a major
//!   prunes at step 6, a seam crate-private until its form is ruled;
//! - the finalization registry ([`finalize`], 5a.7): [`FinalRegistry`],
//!   with young and old lists, the [`WeakRegistry`]'s `finals`, which a
//!   major classifies at its step 7 and the embedder drains in id order.
//! - the heap verifier ([`verify`](mod@verify), 5a.9): a walk from the roots that
//!   checks each word against the metadata and the layout table, and after
//!   a major the marks, `END` bits and live counts, reporting each
//!   [`Violation`];
//! - the conformance suite (`conformance`, 5a.8, tests only): the entries
//!   §14 asks of every collector, run on `MarkRegion`, a `NullGc` that
//!   frees nothing and a naive reference collector, through an adapter
//!   until the `Collector` impls.
//!
//! The rest of the spaces and the collector come in the items after these
//! (5a.7 to 5a.12). Unsafe code here
//! follows core's rules: `unsafe_op_in_unsafe_fn` is denied, and every
//! `unsafe` block says why it is sound (`undocumented_unsafe_blocks`).

pub mod attrs;
pub mod budget;
mod cells;
pub mod collector;
pub mod config;
#[cfg(test)]
mod conformance;
pub mod finalize;
#[doc(hidden)]
pub mod foreign;
mod host;
pub mod layout;
pub mod mark_region;
pub mod meta;
pub mod mutator;
pub mod pending;
pub mod pin;
pub mod reservation;
pub mod roots;
mod slot;
pub mod space;
pub mod stats;
pub mod table;
#[cfg(any(test, feature = "test-model"))]
pub mod test_model;
pub mod verify;
pub mod visit;
pub mod vm;
mod weak;
mod word;

pub use attrs::GcAttrs;
pub use collector::{
    AllocKind, CollectionKind, Collector, HeapError, MutatorSet, Oom, ThreadGcState, WeakRegistry,
};
pub use config::{HeapConfig, HeapPolicy};
pub use finalize::{FinalCounts, FinalKind, FinalRegistry};
pub use host::{GENERATION_BITS, Generation, HostId};
pub use layout::{LayoutPromise, LayoutTable, ObjectModel, Tag};
pub use mark_region::{EmbedderSteps, EpilogueStep, MarkRegion, MarkStats};
pub use meta::MetaByte;
pub use mutator::{Mutator, event};
pub use pending::{PendingCounts, PendingKeys};
pub use pin::{PinTable, PinToken};
pub use reservation::Reservation;
pub use roots::{RootSet, RootToken, Roots};
pub use slot::{HeapSlot, Unit, UnitSlot};
pub use space::marker::{KindMarks, MarkCounts};
pub use stats::{ArenaCounts, GcStats, PhaseTimes};
pub use table::HeapTable;
pub use verify::{VerifyPhase, VerifyReport, Violation, verify};
pub use visit::{RootPass, RootProvider, SlotVisitor, WalkState};
pub use vm::{VirtualMemory, default_vm};
pub use weak::HostTable;
pub use word::{Address, BWP, DEAD_SLOT, GC_POISON, STAMP_SHIFT, Word};

/// Whether the stale-reference checks are compiled in (#621): in a debug
/// build, and in a release build with the `gc-check` feature. Core's
/// `heap::GC_CHECK` reads its own cfg; every shape that crosses into core and
/// differs with the checks is decided by this one.
pub const GC_CHECK: bool = cfg!(any(debug_assertions, feature = "gc-check"));
