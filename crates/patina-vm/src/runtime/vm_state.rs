//! `VmState` — the complete mutable state of the VM during execution.
//!
//! Procedure calls and nonlocal transfers live in `runtime::control`.
//! This module owns state, the dispatch loop, GC safe points, library loading,
//! and global-binding invalidation. See `docs/VM_RUNTIME.md` for the design.

pub(super) mod gc_roots;
mod lent;
mod primitive_call;
mod running;

#[cfg(feature = "test-support")]
pub(crate) use gc_roots::collect_with_a_frame_at_an_unmapped_pc;
use gc_roots::switches;
pub(crate) use lent::LentDriver;
pub(super) use lent::lend_for_load;
pub(super) use primitive_call::{PrimitiveCall, leaving_on_failure};
use running::{Running, Step};

use super::control::{
    Reentry, WindStub, abort_to_prompt, above_callback_frame, across_reentry, call_any, call_value,
    call_value_with_probe, callback_step, capture_delimited, classify_error, cx_call_failed,
    exec_call_primitive, exec_call_primitive_direct, find_prompt, finish_delimited_invoke,
    invoke_step, is_catchable, park_escape, pop_resolved_prompts, push_invoke_step, raise_step,
    register_after_the_load, resume_step, spread_apply_args, step_wind_jump, step_wind_jump_with,
    tail_call_value, tail_call_value_with_probe, tail_invoke_delimited, unpack_values,
    vm_raise_value, wind_step,
};
use super::execution_state::ReturnFrame;
use crate::compiler::liveness::{check_operands, destination};
use crate::error::{VmError, frame_refusal};
use crate::types::code_object::{CodeBody, CodeObject, CodeRef, RegisterMapCensus, RegisterMaps};
use crate::types::continuation::{
    DELIMITED_HEAD_WORDS, DynamicWindRecord, FULL_HEAD_WORDS, VmContinuation,
    VmDelimitedContinuation, count_word,
};
use crate::types::frame_stack::{NoRoom, make_bottom_frame, starts_at_a_bottom_frame};
use crate::types::instruction::{
    ClosureCode, ControlForm, Instruction, PrimitiveEntry, PrimitiveFnId, Right, TestOp,
    literal_operand,
};
use crate::types::{CallFrame, CodeObjectId, ConstIdx, Depth, Reg};
use patina_core::environment::Environment;
use patina_core::heap::{Heap, SharedHeap};
use patina_core::procedure::Procedure;
use patina_core::tagged_value::TaggedValue;
use patina_core::{
    AssertNoGc, AssertNoGcCount, AtCall, Carrier, CollectKind, GC_CHECK, GcController,
    GcDeferGuard, GcDriver, GcMode, LinkIdx, LinkTable, LiteralPool, NamespaceView, SourceLocation,
    Stretch, Trace,
};
use patina_primitives::PrimitiveRegistry;
use patina_runtime::HasDiagnostic;
use patina_runtime::abandoned_form::AbandonedForm;
use patina_runtime::{LibraryLoaderRegistry, LibraryRegistry};
use rustc_hash::FxHashMap;

use std::cell::RefCell;
use std::mem::MaybeUninit;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

// ─────────────────────────────────────────────────────────────────────────────
// VmState
// ─────────────────────────────────────────────────────────────────────────────

/// The complete mutable state of the VM during execution.
///
/// Its trace (derived, #686) is the VM's root set, which the running machine
/// lends to each collection (#682): the dynamic extents, the parked escape
/// value and the scratch arguments, the stubs' code descriptors and the
/// running code's, the global environment, and the step tracer's
/// snapshots; and, by the walk of the frames that `trace_roots` runs after
/// it, the register stack, frames and registers (#906, #908,
/// `gc_roots::trace_frames`). A continuation is a heap object, which the
/// collector traces like any other (#945). The code store is not
/// traced: a unit's code lives while one of its descriptors is marked, and
/// each descriptor traces its constants and its unit's link table (#943).
/// Pinned by the sentinel test `every_vm_state_root_is_traced`.
#[derive(Trace)]
pub struct VmState {
    /// Coupled frame/register and dynamic-extent storage (VM_RUNTIME §5.6).
    pub(super) execution: super::execution_state::ExecutionState,
    /// Value carried by a continuation that escaped past a re-entry boundary,
    /// parked between the transfer and the dispatch loop that resumes
    /// with it. A field rather than a return value because the
    /// `ApplyContext` methods return `Result<T, EvalError>` and cannot say
    /// "escaped". Mirrors the tree-walker's `set_pending_escape` /
    /// `take_pending_escape` pair (`Evaluator`'s, in `eval/mod.rs`) — same
    /// split, same reason, and traced for the same reason.
    ///
    /// Traced while it is set: between the stash in `park_escape` and the
    /// `take()` in `run_loop_until` the value is reachable from nowhere else.
    /// No safe point runs inside that window today, so the trace is
    /// future-proofing, as `scratch_args`' is.
    pub(super) pending_escape: Option<TaggedValue>,
    /// What a load-step stub's load answered (#947): the library, or the
    /// error its load failed with, set by `LoadLibraryAtCall` only in the
    /// frame that holds the load's own in-flight mark, and taken by the
    /// `ResumePrimitive` after it, which resumes the primitive with it
    /// (`control::load_at_call`); `execute` drops one a form left. It needs
    /// no trace however long it is held, which no safe point decides: the
    /// library registry's entry keeps the library whole, and an error holds
    /// no value.
    #[trace(
        skip,
        reason = "a library, which the library registry's entry for it keeps whole, or an error, \
                  which holds no value: nothing of its own to trace however long it is held"
    )]
    pub(super) pending_load: Option<patina_primitives::LoadOutcome>,
    /// Whether an error has abandoned the form being run, whose `after` thunks
    /// are now running ([`run_top_frame`]). An `exit` that ends then leaves the
    /// process to whoever reports the error.
    #[trace(skip, reason = "a flag")]
    pub(super) form_abandoned: bool,
    /// The re-entry boundaries the machine is inside, outermost first: one per
    /// [`across_reentry`](super::control) still on the Rust stack — a primitive
    /// running a callback, `eval`'s compile, a library's load.
    ///
    /// A full continuation records them at capture
    /// (`VmContinuation::reentry`), and its arrival leaves every one it was not
    /// captured inside. An abort leaves every one that was not there when its
    /// prompt was opened, which the prompt's depth says
    /// ([`Self::boundaries_around`]). Nothing else about the frames can: a
    /// callback's own continuation, captured after a tail call popped its frame,
    /// and one captured before the primitive was called restored byte-identical
    /// machines (#469, #472, #474); one captured outside at a deeper stack
    /// restores more frames than the callback's loop started with (#473); and an
    /// abort's landing can sit at exactly the depth a callback's return leaves
    /// (#177).
    ///
    /// So the frames under a boundary that is on here are always those it was
    /// entered with: what would replace them leaves it. The dispatch loop that
    /// runs in it can end by the depth of the stack, and what a boundary has
    /// left can return to is its own stub frame (`control::callback_stub`),
    /// never another boundary's (#1066).
    #[trace(skip, reason = "re-entry boundaries: ids and stack depths")]
    pub(super) reentry: Vec<Boundary>,
    /// The id the next boundary takes.
    #[trace(skip, reason = "the next boundary id")]
    pub(super) next_reentry: u64,
    /// Set by a transfer that leaves some of the boundaries on
    /// [`Self::reentry`], a full continuation's arrival (`step_wind_jump`) or an
    /// abort's landing (`abort_to_prompt`): how many of them it keeps
    /// ([`Self::leave_boundaries`]). Each dispatch loop and `across_reentry`
    /// inside the rest unwinds rather than resuming. Cleared by the loop that
    /// takes the transfer, which is inside the boundaries kept, and by
    /// `execute`.
    #[trace(skip, reason = "a count")]
    pub(super) reentry_kept: Option<usize>,
    /// The loaded code, each in the slot its `CodeObjectId` names (#352),
    /// and `None` for an empty slot, which [`VmState::load_unit`] gives to
    /// other code. Each slot names its code's descriptor, weakly, and the
    /// body the descriptor's entry in the heap's code store owns (#943).
    ///
    /// **Code liveness follows the marks** (#943, `PRD/GC_PRD.md` §9.7). A
    /// slot keeps nothing alive: a unit's code lives while any of its
    /// descriptors is marked, by a frame, a captured continuation, a
    /// closure, the running code or another member's constants, and its
    /// slots are let go by one of two paths, whichever comes first:
    /// - the code-release hook: a sweep that frees a descriptor moves its
    ///   body to the heap's pending list with its unit, and
    ///   [`Self::absorb_dead_code`] empties its slot after the collection,
    ///   and lets go of the unit once its last member has gone;
    /// - or the release of a finished form's unit that never escaped
    ///   ([`VmState::release_unit_if_unescaped`]), with no collection.
    #[trace(
        skip,
        reason = "weak: descriptors that frames, closures, constants and stub slots root, and the bodies their entries own (#943)"
    )]
    code_slots: Vec<Option<CodeSlot>>,
    /// The ids the next code loaded is given, one for each empty slot: the
    /// slot with the generation after the code it last held. A slot that has
    /// used every generation is left out, and stays empty (#352).
    #[trace(skip, reason = "code ids")]
    free_code_ids: Vec<CodeObjectId>,
    /// The units loaded and not yet let go, keyed by the id each runs from:
    /// a top-level form's code, with the code of the lambdas in it. Its
    /// size is `(gc-stats)`'s `code-units` (#836).
    #[trace(skip, reason = "code ids and a flag")]
    code_units: FxHashMap<CodeObjectId, CodeUnit>,
    /// The descriptor of the one-instruction stub each step of a
    /// continuation jump runs in (`wind_jump_stub`). Built on the first jump
    /// that has a wind thunk to run; most states never build one. Each stub
    /// field below holds its stub's descriptor, a root, which keeps it and
    /// its body for the machine's life (#942): a stub belongs to no unit,
    /// and is never let go.
    pub(super) wind_jump_code: Option<TaggedValue>,
    /// The six-instruction stub the *value* form of `dynamic-wind` runs
    /// in (`value_wind_stub`). Built on the first such call; a program that
    /// only ever calls `dynamic-wind` in head position never builds one.
    pub(super) value_wind_code: Option<TaggedValue>,
    /// The two-instruction stub the *value* form of `call-with-values`
    /// runs in (`value_cwv_stub`). Built on the first such call.
    pub(super) value_cwv_code: Option<TaggedValue>,
    /// The one-instruction stubs an abort's prompt handler is tail-called
    /// from (`abort_handler_stub`, #1029), one per shape of its call
    /// (`abort_step::ONE`, `TWO` and `LIST`). Each is built on the first
    /// abort of its shape; a program with no prompts builds none.
    pub(super) abort_handler_codes: [Option<TaggedValue>; super::control::abort_step::SHAPES],
    /// The one-instruction stub each step of a composable invoke's
    /// extent re-entry runs in (`invoke_step_stub`). Built on the first
    /// invoke that has a `before` thunk to run.
    pub(super) invoke_step_code: Option<TaggedValue>,
    /// The three-instruction stub `with-exception-handler` calls its thunk
    /// in (`handler_stub`). Built on the first such call.
    pub(super) handler_code: Option<TaggedValue>,
    /// The stub whose frame stands for a Rust primitive while a procedure it
    /// called runs (`callback_stub`, #1066). Built on the first such call.
    pub(super) callback_code: Option<TaggedValue>,
    /// The three-instruction stub a raise's handler is called in
    /// (`raise_step_stub`). Built on the first raise that reaches a
    /// handler; a program that never raises never builds one.
    pub(super) raise_step_code: Option<TaggedValue>,
    /// The three-instruction stub a delayed promise's thunk is run in
    /// (`force_stub`). Built on the first `force` of a promise not yet done.
    pub(super) force_code: Option<TaggedValue>,
    /// The three-instruction stubs a resumable primitive's call runs
    /// in (`resume_stub`), one per argument count up to
    /// `resume_step::INLINE_ARGS` and one that spreads a list for more, and
    /// of the one its collection runs in (`collect_stub`, #639). Each built
    /// on the first such call.
    pub(super) resume_codes: [Option<TaggedValue>; super::control::resume_step::VARIANTS],
    /// `%parameter-set!`'s registry index, which a call `(p v)` of a
    /// parameter object runs (#478); looked up once, here, not per call.
    #[trace(skip, reason = "a registry index")]
    parameter_set: Option<usize>,
    /// The program's global environment, which `interaction-environment`
    /// answers, during a library's load as after it (#823), and the root of
    /// the program's namespace. A frame's globals are read and defined
    /// through its unit's link table, linked where the unit was compiled
    /// (#836), never through this, and no closure holds an environment.
    /// `Environment` has interior mutability, so no outer `RefCell` is needed.
    globals: Rc<Environment>,
    /// The heap, shared with `patina-runtime` primitives.
    #[trace(skip, reason = "a handle to the heap, which the collector is marking")]
    heap: SharedHeap,
    /// Registry of all primitive procedures.
    #[trace(skip, reason = "primitive functions and their names")]
    primitive_registry: Rc<PrimitiveRegistry>,
    /// Bitset over registry indices: primitives that a top-level `define`,
    /// `set!` or import took from a binding code compiled before may stand on.
    /// `CallPrimitive` sites check their bit and deoptimize to the
    /// name-lookup `Call` path when it is set, so rebinding a primitive name
    /// behaves exactly as it did before `CallPrimitive` emission.
    #[trace(skip, reason = "a bitset over registry indices")]
    shadowed_primitives: Vec<u64>,
    /// The same for the two control forms pass 5 compiles to a sequence of
    /// their own, one bit each (`ControlForm::bit`): set when a global
    /// binding holding the form's procedure is given another value, after
    /// which `JumpUnlessShadowed` sends every such site to an ordinary call.
    /// Separate from `shadowed_primitives` because `dynamic-wind` has no
    /// registry entry to index it by.
    #[trace(skip, reason = "a bitset")]
    shadowed_controls: u8,
    /// Bitset over registry indices: primitives that a host has replaced in
    /// the registry since the machine was made ([`Self::register_primitive`]).
    /// Code loaded before may hold the old one's handler
    /// (`PrimitiveEntry`), so every site of one asks the registry.
    #[trace(skip, reason = "a bitset over registry indices")]
    replaced_primitives: Vec<u64>,
    /// The compiled tier (#1441), if it is on.
    #[cfg(feature = "jit")]
    #[trace(
        skip,
        reason = "machine code, which names values where their descriptors hold them"
    )]
    pub(crate) jit: Option<crate::jit::Jit>,
    /// Reusable argument buffer for `CallPrimitive` dispatch, taken out of
    /// the state (`mem::take`) for the duration of each call so re-entrant
    /// primitives see an empty buffer and simply allocate — only nested
    /// primitive calls pay an allocation; the common depth-1 case is
    /// allocation-free. An allocation pool, never read for meaning after a
    /// call returns — never a channel for values, which travel in registers.
    ///
    /// Emptied when each call is done, before it goes back. It is traced as
    /// a root (`VmState`'s trace), so the arguments of the last call left in it
    /// would live until the next call reused it: a key passed to
    /// `make-ephemeron` kept its pair whole through a `(gc)` that a procedure
    /// value's tail call made (#639).
    ///
    /// Empty at every safe point, so pinned: nothing would be updated.
    pub(super) scratch_args: Vec<TaggedValue>,
    /// Structured tracer for instruction-level debugging.
    ///
    /// Traced: the register snapshots it holds between its pre- and
    /// post-instruction hooks. Safe points are borrow-free, so the trace's
    /// borrow cannot conflict.
    tracer: Option<crate::tracer::TracerHandle>,
    /// Shared library registry for `load_scheme_library` in eval primitives.
    /// `None` for bare low-level states without library services.
    #[trace(
        skip,
        reason = "a root provider of its own, which the backend registers with the heap (`VmBackend::library_roots`, #682)"
    )]
    library_registry: Option<Rc<RefCell<LibraryRegistry>>>,
    /// Shared library loader registry for `load_scheme_library` in eval primitives.
    /// `None` for bare low-level states without library services.
    #[trace(skip, reason = "loaders, which hold no values")]
    loader_registry: Option<Rc<RefCell<LibraryLoaderRegistry>>>,
    /// Virtual filesystem for all file I/O operations.
    #[trace(skip, reason = "the filesystem")]
    fs: Arc<dyn patina_core::FileSystem>,
    /// Garbage collector policy and state (see `docs/GC_DESIGN.md`).
    /// Serviced at the dispatch-loop safe point; always adaptive outside the
    /// differential test lanes. Behind a `RefCell` so `collect` can take
    /// `&VmState` as a root while mutating the collector.
    #[trace(skip, reason = "the collector's policy and statistics")]
    gc: RefCell<GcController>,
    /// The heap's carrier (`Heap::mutator`, #699), cached at construction so
    /// dispatch-loop entry costs no heap borrow and a poll (a frame's entry,
    /// a transfer's return, #700) is a single load of its poll word.
    #[trace(skip, reason = "the carrier's event words: no value")]
    mutator: Pin<Rc<Carrier>>,
    /// The heap's instance (`Heap::instance`, #703), cached at construction
    /// so a call of a primitive that takes the context lends it to the
    /// context with no heap borrow and no count (#706). A heap keeps one
    /// instance for its life; what changes is inside it.
    #[trace(skip, reason = "the interpreter's metadata: no value")]
    instance: Rc<patina_core::Instance>,
    /// The carrier's driver, the capability to collect (#702), lent by the
    /// driver entry (`execute`) to the loop it runs, for that loop's polls,
    /// and by a load stub's `LoadLibraryAtCall` to the body loops of the load
    /// it starts (`LoopDriver::Lent`, #948): `None` in every other nested
    /// loop, which hides the driver for its extent and runs under a
    /// `NoGcScope` (`run_loop_until`), and while that instruction has
    /// lent it, between the load's loops. A field, so the polls reach it only
    /// when something is posted, rather than each dispatch being handed it
    /// (#700).
    #[trace(skip, reason = "the capability to collect: no value")]
    driver: Option<GcDriver>,
    /// The heap's count of open `AssertNoGc` windows, cached at
    /// construction as `mutator` is, so that every poll checks that none is
    /// open with no heap borrow (`poll`, #864). Empty in a plain release
    /// build, which keeps no count.
    #[trace(skip, reason = "a count of open windows: no value")]
    assert_no_gc: AssertNoGcCount,
    /// The stack's cap in bytes (#907, `PRD/GC_PRD.md` §11.1): the most
    /// [`ExecutionState::top_bytes`](super::execution_state::ExecutionState::top_bytes)
    /// may reach. The machine is built with it, and its register stack's
    /// reservation is made for it (#908's 7c): the cap is what was asked
    /// for, or the reservation's size where the system gave less.
    #[trace(skip, reason = "a number of bytes")]
    stack_cap: usize,
    /// The soft limit: the cap less [`STACK_RESERVE`]. The frame entry that
    /// crosses it raises `&stack-exhausted`, and the reserve above it is the
    /// handler's room. What the poll word holds while the limit is armed.
    #[trace(skip, reason = "a number of bytes")]
    stack_soft: usize,
    /// Whether `&stack-exhausted` has been raised and the stack has not yet
    /// come back to the soft limit: the reserve is open, the poll word holds
    /// the cap, and a frame entry past it is the hard cap. Closed, and the
    /// soft limit armed again, by [`VmState::rearm_stack_limit`] once the
    /// stack top is at or below the soft limit, with no margin (the owner's
    /// ruling on Q6, 2026-11-24, on #782).
    #[trace(skip, reason = "a flag")]
    stack_reserve_open: bool,
}

/// The room a handler for `&stack-exhausted` runs in: the last MiB under
/// the cap (`PRD/GC_PRD.md` §11.1).
pub(super) const STACK_RESERVE: usize = 1 << 20;

/// The least a stack's reservation may be, where the system refuses the
/// cap: the least cap a configuration gives (`STACK_CAP_FLOOR`).
const STACK_FLOOR: usize = patina_core::heap::budget::STACK_CAP_FLOOR as usize;

/// Where a capture's copy of the stack comes from (#945): what
/// [`VmState::alloc_vm_continuation`] copies into the object's words.
pub(super) enum CaptureFrames<'a> {
    /// The live stack, from this depth up: all of it for a full capture,
    /// the frames above a prompt's depth for a delimited one.
    Live(Depth),
    /// A copy built beside the machine, all of it: an abort's landing,
    /// the stack under its prompt with the handler's stub on top, or a
    /// test's stack.
    Copy(&'a crate::types::FrameStack),
}

impl CaptureFrames<'_> {
    /// The words to copy, and the copy's base
    /// (`FrameStack::words_to_copy`).
    fn words<'s>(
        &'s self,
        execution: &'s super::execution_state::ExecutionState,
    ) -> (&'s [patina_core::ValueSlot], usize) {
        match self {
            CaptureFrames::Live(depth) => execution.stack().words_to_copy(depth.bytes()),
            CaptureFrames::Copy(stack) => stack.words_to_copy(0),
        }
    }
}

/// The frames and the registers a continuation's copy holds, for the
/// census's hooks, and `(0, 0)` in a build without the census, which walks
/// nothing (`FrameStack::census_shape`).
fn copy_census_shape(copy: &[patina_core::ValueSlot], base: usize) -> (usize, usize) {
    if patina_core::census::GC_CENSUS {
        let frames = crate::types::frame_stack::Frames::of_copy(copy, base).count();
        (
            frames,
            copy.len() - frames * crate::types::frame_stack::HEADER_WORDS,
        )
    } else {
        (0, 0)
    }
}

/// A cap in bytes as the machine keeps it. One past what an address space
/// holds is taken as that: 2^47 bytes, which no stack reaches and which
/// fits a fixnum.
fn clamp_stack_cap(cap: u64) -> usize {
    usize::try_from(cap).unwrap_or(usize::MAX).min(1 << 47)
}

/// A unit [`VmState::load_unit`] loaded and linked, and the window over it
/// (#836): from the load until its frame is pushed or a closure names it,
/// nothing roots the unit's descriptors, which the code store holds weakly,
/// so a collection there would free them and let the unit go, and with it
/// the placeholders and the namespace the table they hold links (#943); an
/// `AssertNoGc` covers that stretch instead of an argument about where the
/// polls are. [`execute`] and [`execute_nested`] take the unit and close
/// the window once its frame holds its code.
///
/// Its window is empty in a plain release build, which keeps no count of
/// windows.
#[must_use = "run the unit (`execute`, `execute_nested`) or take its window"]
pub struct LoadedUnit {
    id: CodeObjectId,
    /// The top code's descriptor (#942), which only the window covers until
    /// a frame or a closure holds it.
    desc: TaggedValue,
    window: AssertNoGc,
}

/// A slot of the code store holding code (#943): its id, its descriptor,
/// held weakly, its body, which the descriptor's entry owns, and the unit
/// it belongs to. Read only while the slot holds the code, while the body
/// lives: the hook empties the slot when the body leaves the entry for the
/// pending list, and the release when it takes the body out.
#[derive(Clone, Copy)]
struct CodeSlot {
    id: CodeObjectId,
    desc: TaggedValue,
    body: *const CodeBody,
    /// The id the code's unit runs from; a stub's own, which no unit has.
    unit: CodeObjectId,
}

/// A unit loaded and not yet let go (#943): its members, top first, how
/// many of them are loaded still, its escaped bit, which every member
/// shares (`CodeBody::escaped`), and the depth of the stack its top frame
/// was pushed on, once it has been.
struct CodeUnit {
    members: Vec<CodeObjectId>,
    loaded: usize,
    escaped: crate::types::code_object::Escaped,
    /// Where the unit's frame was pushed (`push_top_frame`, or the entry of
    /// a `Step::Eval`'s unit): a release finds the stack back there once
    /// the form's frames are gone, and above it when an error left them.
    entered_at: Option<Depth>,
}

impl LoadedUnit {
    /// The id the unit runs from: its top code object's.
    pub fn id(&self) -> CodeObjectId {
        self.id
    }

    /// The top code's descriptor, and the window, for a caller that makes
    /// the unit's frame or closure itself and drops the window once that
    /// holds the unit.
    pub fn into_parts(self) -> (TaggedValue, AssertNoGc) {
        (self.desc, self.window)
    }
}

impl VmState {
    /// Say that the transfer being made keeps the first `kept` re-entry
    /// boundaries and leaves the rest ([`Self::reentry_kept`]).
    pub(super) fn leave_boundaries(&mut self, kept: usize) {
        self.reentry_kept = (kept < self.reentry.len()).then_some(kept);
    }

    /// How many of the re-entry boundaries now on the Rust stack were there when
    /// the stack was `depth` deep, for a prompt opened then: a prompt opened
    /// inside a boundary is above the frame that a primitive's callback has
    /// there, or a loaded form's.
    pub(super) fn boundaries_around(&self, depth: Depth) -> usize {
        self.reentry.partition_point(|b| b.outside < depth)
    }

    /// Whether a transfer is under way that ends in the re-entry boundary now
    /// innermost: a value is parked, and every boundary the transfer leaves has
    /// unwound.
    pub(super) fn escaped_to_here(&self) -> bool {
        let active = self.reentry.len();
        self.pending_escape.is_some() && self.reentry_kept.is_none_or(|kept| kept >= active)
    }

    /// Call `handler`, a primitive that takes the context, on `args`: the
    /// context made where the call is, and the argument words handed over
    /// as its values with no copy (#706).
    pub(crate) fn call_cx(
        &self,
        handler: patina_primitives::CxHandler,
        args: &[TaggedValue],
    ) -> Result<TaggedValue, patina_primitives::EvalError> {
        // SAFETY: the VM calls a primitive inside one instruction, between
        // its safe points, and a primitive that takes the context cannot
        // call back, so it reaches none: nothing collects while it runs. Its
        // arguments are the call's, read from the registers as it was made.
        unsafe {
            patina_core::heap::cx::enter_call(
                &self.heap,
                &self.mutator,
                &self.instance,
                args,
                |cx, args| handler(cx, args).map(patina_core::Value::tagged),
            )
        }
    }

    /// Run `step`, one half of a resumable primitive or a higher-order
    /// primitive, in a context made where the call is, with the argument
    /// words handed over as its values: how the registry runs either (#706).
    pub(super) fn step_cx(
        &self,
        args: &[TaggedValue],
        step: patina_primitives::StepFn<'_>,
    ) -> Result<patina_primitives::TaggedStep, patina_primitives::EvalError> {
        // SAFETY: as `call_cx`'s. The VM runs the primitive inside one
        // instruction, between its safe points. A resumable primitive's half
        // answers a step rather than calling back; a higher-order primitive
        // calls back on a nested loop (`apply_in`), as `eval`'s check runs
        // one in expanding a form. Such a loop opens a `NoGcScope` and has no
        // driver (#702): nothing collects while the primitive runs. The one
        // nested loop that has one, a load stub's lent load (#948), starts
        // at its own instruction, after the primitive's half has returned
        // its step, never beneath the primitive's context. Its
        // arguments are the call's, or the state and result `resume_stub`'s
        // frame held, read from the registers as it was made.
        unsafe {
            patina_core::heap::cx::enter_call(
                &self.heap,
                &self.mutator,
                &self.instance,
                args,
                |cx, args| step(cx, args),
            )
        }
    }

    /// A machine over `heap`, whose global environment `globals` lives on
    /// it, collecting in the mode the environment selects.
    pub fn new(heap: SharedHeap, globals: Rc<Environment>) -> Self {
        Self::with_gc_mode(heap, globals, GcMode::from_env())
    }

    /// A machine over a fresh heap and an empty global environment on it:
    /// for a test that drives the machine directly. Not an interface.
    #[doc(hidden)]
    pub fn on_a_fresh_heap() -> Self {
        let heap = patina_core::heap::new_shared_heap();
        let globals = Rc::new(Environment::with_heap(&heap));
        Self::new(heap, globals)
    }

    /// A machine collecting in `mode`, whatever the environment says: for a
    /// test that compares collecting with not collecting (#626). Its stack
    /// has the default cap (`HeapConfig::stack_cap`), whatever the
    /// environment says of that too.
    pub(crate) fn with_gc_mode(heap: SharedHeap, globals: Rc<Environment>, mode: GcMode) -> Self {
        let cap = patina_core::HeapConfig::new().stack_cap();
        Self::with_gc_mode_and_stack_cap(heap, globals, mode, cap)
    }

    /// [`Self::with_gc_mode`] with a stack cap of `stack_cap` bytes (#907),
    /// which the machine has from here on: the register stack's
    /// reservation is made for it (#908's 7c), and the soft limit armed
    /// [`STACK_RESERVE`] under it. The backend builds its machine with its
    /// configuration's cap, which is never under 2 MiB.
    pub(crate) fn with_gc_mode_and_stack_cap(
        heap: SharedHeap,
        globals: Rc<Environment>,
        mode: GcMode,
        stack_cap: u64,
    ) -> Self {
        let stack_cap = clamp_stack_cap(stack_cap);
        let mut registry = PrimitiveRegistry::new();
        patina_primitives::register_all(&mut registry);
        // `globals` lives on `heap`: an environment keeps no handle to its
        // heap (#704), so the machine is handed both.
        debug_assert_eq!(globals.heap_id(), heap.borrow().id());
        // Pairing heap with controller: install the policy's trigger
        // threshold (a bare heap defaults to inert) and cache the pending
        // flag the safe point reads.
        let gc = GcController::new(mode);
        GcController::note_backend("vm");
        heap.borrow().set_gc_threshold(gc.current_threshold());
        let mutator = Pin::clone(heap.borrow().mutator());
        let instance = Rc::clone(heap.borrow().instance());
        let assert_no_gc = AssertNoGcCount::of(&heap);
        let parameter_set = registry.resolve_index("scheme.base/%parameter-set!");
        // A test's lane that asks for the tier must not pass without it.
        #[cfg(not(feature = "jit"))]
        for name in ["PATINA_JIT", "PATINA_JIT_EXIT", "PATINA_JIT_STOP"] {
            let asked = std::env::var(name).unwrap_or_default();
            assert!(
                matches!(&*asked, "" | "off"),
                "{name}={asked}: this build has no compiled tier (feature `jit`)"
            );
        }
        let mut state = Self {
            execution: super::execution_state::ExecutionState::with_stack_cap(
                stack_cap,
                STACK_FLOOR,
                Pin::clone(&mutator),
            ),
            pending_escape: None,
            pending_load: None,
            form_abandoned: false,
            reentry: Vec::new(),
            next_reentry: 1,
            reentry_kept: None,
            code_slots: Vec::new(),
            free_code_ids: Vec::new(),
            code_units: FxHashMap::default(),
            wind_jump_code: None,
            value_wind_code: None,
            value_cwv_code: None,
            abort_handler_codes: [None; super::control::abort_step::SHAPES],
            invoke_step_code: None,
            handler_code: None,
            callback_code: None,
            raise_step_code: None,
            force_code: None,
            resume_codes: [None; super::control::resume_step::VARIANTS],
            parameter_set,
            globals,
            heap,
            primitive_registry: Rc::new(registry),
            shadowed_primitives: Vec::new(),
            shadowed_controls: 0,
            replaced_primitives: Vec::new(),
            #[cfg(feature = "jit")]
            jit: None,
            scratch_args: Vec::new(),
            tracer: None,
            library_registry: None,
            loader_registry: None,
            fs: Arc::new(patina_core::NativeFs),
            gc: RefCell::new(gc),
            mutator,
            instance,
            driver: None,
            assert_no_gc,
            stack_cap: 0,
            stack_soft: 0,
            stack_reserve_open: false,
        };
        state.arm_stack_cap(stack_cap);
        state
    }

    /// Give the machine another stack cap, in bytes, and a reservation for
    /// it: for a test that wants a small one. The stack holds no frame.
    #[cfg(test)]
    pub(crate) fn set_stack_cap(&mut self, cap: u64) {
        let cap = clamp_stack_cap(cap);
        self.execution
            .reserve_stack(cap, STACK_FLOOR, Pin::clone(&self.mutator));
        self.arm_stack_cap(cap);
    }

    /// Hold the stack to `cap` bytes, for which its reservation was made,
    /// and arm the soft limit [`STACK_RESERVE`] under it (#907). The
    /// reservation is the cap rounded up to a page, or less where the
    /// system refused that much address space (`Reservation::new`): the
    /// cap that holds is the smaller of the two, and `(gc-stats)`'s
    /// `stack-limit` reads it.
    fn arm_stack_cap(&mut self, cap: usize) {
        let cap = cap.min(self.execution.stack_capacity());
        self.stack_cap = cap;
        self.stack_soft = cap.saturating_sub(STACK_RESERVE);
        self.stack_reserve_open = false;
        self.set_stack_limit(self.stack_soft);
        self.mutator.set_stack_cap(cap);
    }

    /// Put `bytes` in the poll word as the stack's limit: as the address a
    /// stack that deep has its top at (#908's 7c, `PRD/GC_PRD.md` §12),
    /// which the frame-entry check compares the top's address with.
    fn set_stack_limit(&self, bytes: usize) {
        self.mutator
            .set_stack_limit(self.execution.stack_address(bytes));
    }

    /// A push the stack's reservation refused (#908's 7c): no frame was
    /// written. The reservation ends at the cap or within a page past it,
    /// so this is the stack at its cap, answered as
    /// [`Self::stack_exhausted`] answers that.
    #[cold]
    #[inline(never)]
    pub(super) fn no_stack_room(&mut self, _refused: NoRoom) -> VmError {
        self.stack_exhausted()
    }

    /// Push a stub's frame (`ExecutionState::push_frame`), or answer the
    /// stack's exhaustion where its reservation has no room for it.
    pub(super) fn push_frame(
        &mut self,
        code: CodeRef,
        closure: TaggedValue,
        return_reg: u16,
    ) -> Result<usize, VmError> {
        match self.execution.push_frame(code, closure, return_reg) {
            Ok(base) => Ok(base),
            Err(refused) => Err(self.no_stack_room(refused)),
        }
    }

    /// The stack met the limit the poll word held (#907). With the soft
    /// limit armed, this is the first exhaustion: the reserve opens, so that
    /// the handler has the last MiB, and the catchable condition is raised.
    /// With the reserve open already, a handler has run through it: the
    /// hard cap, which nothing catches.
    ///
    /// The reserve opens only where the stack has reached it. A re-entry
    /// refused under the soft limit ([`Self::check_stack_bytes`]) raises
    /// the condition with the limit still armed: its handler runs below
    /// the limit, and meets it like any other code if it goes that deep.
    #[cold]
    #[inline(never)]
    fn stack_exhausted(&mut self) -> VmError {
        let cap = self.stack_cap as u64;
        if self.stack_reserve_open {
            return VmError::StackOverflow { cap };
        }
        if self.execution.top_bytes() >= self.stack_soft {
            self.stack_reserve_open = true;
            self.set_stack_limit(self.stack_cap);
        }
        VmError::StackExhausted { cap }
    }

    /// The error that raises `&heap-exhausted` (5e.9, #1057).
    #[cold]
    #[inline(never)]
    pub(super) fn heap_exhausted(&self) -> VmError {
        let full = self.heap.borrow().heap_full();
        VmError::Primitive(Box::new(patina_primitives::EvalError::heap_exhausted(full)))
    }

    /// Whether the reserve is open: a handler for `&stack-exhausted` has the
    /// last MiB under the cap (#907). What a full continuation captured now
    /// carries (`VmContinuation::stack_reserve_open`).
    #[inline]
    pub(super) fn stack_reserve_open(&self) -> bool {
        self.stack_reserve_open
    }

    /// Whether the reserve would still be open with the stack cut back to
    /// `bytes`: it is open now and `bytes` is above the soft limit. What
    /// [`Self::rearm_stack_limit`] decides for the live stack, for a landing
    /// an abort describes before it travels there.
    #[inline]
    pub(super) fn stack_reserve_open_over(&self, bytes: usize) -> bool {
        self.stack_reserve_open && bytes > self.stack_soft
    }

    /// A continuation has arrived and replaced the stack
    /// (`ExecutionState::restore`): put the limit back to what the
    /// continuation was captured under (#907), `reserve_was_open`. The
    /// reserve's state is part of what a continuation restores, as the
    /// handler stack is. Captured in the extent of a handler for
    /// `&stack-exhausted`, it finds the reserve open again: a `guard` whose
    /// clauses all decline re-enters its handler to raise the condition
    /// again from the raise site (R7RS 7.3), and with the limit armed the
    /// re-entry's own poll would raise a second, different
    /// `&stack-exhausted` in place of the first. Captured anywhere else, it
    /// finds the soft limit armed, whatever the handler it was invoked from
    /// had.
    ///
    /// The state is carried and not read off the stack's height. Taking
    /// every stack above the soft limit for a handler's rests on an
    /// argument about where the polls are: that no closure runs above the
    /// limit, armed, long enough to capture. Where that failed, an arrival
    /// would open the reserve with no condition raised, and the next
    /// exhaustion in the form would be the hard cap. The snapshot's own
    /// word rests on nothing.
    ///
    /// The compare is for a snapshot that says "open" over a stack at or
    /// below the limit, which no capture makes: it keeps the reserve
    /// closed there, as [`Self::rearm_stack_limit`] would.
    pub(super) fn stack_limit_after_arrival(&mut self, reserve_was_open: bool) {
        let open = reserve_was_open && self.execution.top_bytes() > self.stack_soft;
        if open != self.stack_reserve_open {
            self.stack_reserve_open = open;
            self.set_stack_limit(if open {
                self.stack_cap
            } else {
                self.stack_soft
            });
        }
    }

    /// Arm the soft limit again if the reserve is open and the stack top is
    /// at or below the soft limit (#907; the owner's ruling on Q6): called
    /// where a transfer has cut the stack (a continuation's arrival, an
    /// abort's landing), after a collection, and where a form ends or is
    /// abandoned. No margin: a `guard` just under the limit that catches
    /// the condition and recurses again gets a second catchable one, where
    /// a margin would leave the limit disarmed and lose the form at the
    /// hard cap (the design CPython withdrew after 3.9.9). The escape's
    /// after thunks run before it lands, so they still have the reserve.
    #[inline]
    pub(super) fn rearm_stack_limit(&mut self) {
        if self.stack_reserve_open {
            self.rearm_stack_limit_slow();
        }
    }

    #[cold]
    #[inline(never)]
    fn rearm_stack_limit_slow(&mut self) {
        if self.execution.top_bytes() <= self.stack_soft {
            self.stack_reserve_open = false;
            self.set_stack_limit(self.stack_soft);
        }
    }

    /// Refuse a push that takes no poll (a stub's frame) where it would pass
    /// the cap, so that nothing grows the stack beyond it: `num_regs` is the
    /// frame's registers. A closure's entry polls instead, after its push.
    #[inline]
    pub(super) fn check_stack_room(&mut self, num_regs: u16) -> Result<(), VmError> {
        self.check_stack_bytes(
            crate::types::frame_stack::FRAME_HEADER_BYTES
                + num_regs as usize * crate::types::frame_stack::WORD_BYTES,
        )
    }

    /// [`Self::check_stack_room`] for `bytes` more of stack, whatever they
    /// hold: a delimited continuation's re-entry appends its whole region.
    /// What would not fit is an exhaustion at this call: the catchable
    /// condition where the soft limit is armed, as when a region larger
    /// than the reserve is re-entered just under the limit, and the hard
    /// cap where a handler already has the reserve.
    #[inline]
    pub(super) fn check_stack_bytes(&mut self, bytes: usize) -> Result<(), VmError> {
        if self.execution.top_bytes().saturating_add(bytes) > self.stack_cap {
            return Err(self.stack_exhausted());
        }
        Ok(())
    }

    /// Refuse a transfer that would leave the stack holding `bytes`, where
    /// that is past the cap: an abort's landing, which is the stack under
    /// its prompt with the handler's stub on it (`abort_to_prompt`). The
    /// exhaustion is this call's, as [`Self::check_stack_bytes`]'s is.
    #[inline]
    pub(super) fn check_stack_landing(&mut self, bytes: usize) -> Result<(), VmError> {
        if bytes > self.stack_cap {
            return Err(self.stack_exhausted());
        }
        Ok(())
    }

    /// The current global environment. The environment/heap retain their own
    /// interior-mutability APIs; this cannot replace the machine's heap pair.
    pub fn global_env(&self) -> &Rc<Environment> {
        &self.globals
    }

    /// Registry used when compiling calls for this machine.
    pub fn primitive_registry(&self) -> &Rc<PrimitiveRegistry> {
        &self.primitive_registry
    }

    /// Append a host's `primitive` to the registry (#710), answering its
    /// index, or `None` while a run shares the registry.
    pub fn register_primitive(
        &mut self,
        primitive: patina_primitives::PrimitiveFn,
    ) -> Option<usize> {
        let registry = Rc::get_mut(&mut self.primitive_registry)?;
        let before = registry.len();
        let index = registry.register(primitive);
        if index < before {
            set_bit(&mut self.replaced_primitives, index);
        }
        Some(index)
    }

    /// What a site that passes `args` to the primitive `id` need not ask
    /// again at each call ([`PrimitiveEntry`]).
    fn primitive_entry(&self, id: PrimitiveFnId, args: &[Reg]) -> PrimitiveEntry {
        let (index, registry) = (id.0 as usize, &self.primitive_registry);
        let takes = args.len() <= INLINE_ARGS && registry.check_arity(index, args.len()).is_ok();
        PrimitiveEntry(registry.cx_handler(index).filter(|_| takes))
    }

    /// Give each primitive call of `instructions` its entry.
    fn enter_primitives(&self, instructions: &mut [Instruction]) {
        for instr in instructions {
            if let Instruction::CallPrimitive {
                func_id,
                args,
                entry,
                ..
            }
            | Instruction::CallPrimitiveDirect {
                func_id,
                args,
                entry,
                ..
            } = instr
            {
                *entry = self.primitive_entry(*func_id, args);
            }
        }
    }

    /// The heap the machine's values live on, its global environment's
    /// among them.
    pub fn heap(&self) -> &SharedHeap {
        &self.heap
    }

    /// The heap and the coupled state, borrowed apart: for an arrival or a
    /// wind step, which writes the live extent stacks while it reads a
    /// captured extent's words in the heap (#944).
    pub(super) fn heap_and_execution(
        &mut self,
    ) -> (&SharedHeap, &mut super::execution_state::ExecutionState) {
        (&self.heap, &mut self.execution)
    }

    pub(super) fn parameter_set(&self) -> Option<usize> {
        self.parameter_set
    }

    pub(crate) fn fs(&self) -> &Arc<dyn patina_core::FileSystem> {
        &self.fs
    }

    /// Configure both library services together before the backend executes.
    pub(crate) fn configure_libraries(
        &mut self,
        fs: Arc<dyn patina_core::FileSystem>,
        libraries: Rc<RefCell<LibraryRegistry>>,
        loaders: Rc<RefCell<LibraryLoaderRegistry>>,
    ) {
        self.fs = fs;
        self.library_registry = Some(libraries);
        self.loader_registry = Some(loaders);
    }

    /// Tracers receive slices and events, never mutable runtime storage.
    pub fn set_tracer(&mut self, tracer: Option<crate::tracer::TracerHandle>) {
        self.tracer = tracer;
    }

    pub(crate) fn loaded_code_objects(&self) -> usize {
        self.code_slots.iter().flatten().count()
    }
    pub(crate) fn code_store_slots(&self) -> usize {
        self.code_slots.len()
    }

    /// What the loaded code's register maps hold (#905), each unit's table
    /// counted once.
    pub(crate) fn register_map_census(&self) -> RegisterMapCensus {
        let mut census = RegisterMapCensus::default();
        let mut tables = rustc_hash::FxHashSet::default();
        for slot in self.code_slots.iter().flatten() {
            // SAFETY: a slot holds its code only while the body lives
            // (`CodeSlot`).
            let code = unsafe { &*slot.body };
            if let Some(maps) = code.register_roots.as_ref() {
                maps.count(&mut census, &mut tables);
            }
        }
        census
    }

    /// Record that the primitive at `index` had its global binding
    /// overwritten; `CallPrimitive` sites for it deoptimize from now on.
    fn mark_shadowed_primitive(&mut self, index: usize) {
        set_bit(&mut self.shadowed_primitives, index);
        #[cfg(feature = "jit")]
        if let Some(primitive) = self.primitive_registry.get_by_index(index) {
            let mark = crate::jit::marks::of_primitive(&primitive.qualified_name());
            self.mutator.words().mark_redefined(mark);
        }
    }

    /// Record that a binding of `form`'s procedure was given another value;
    /// its sites call their operator from now on.
    fn mark_shadowed_control(&mut self, form: ControlForm) {
        self.shadowed_controls |= form.bit();
        #[cfg(feature = "jit")]
        (self.mutator.words()).mark_redefined(crate::jit::marks::of_control(form));
    }

    /// Has a binding of `form`'s procedure been given another value?
    #[inline]
    pub(crate) fn is_control_shadowed(&self, form: ControlForm) -> bool {
        self.shadowed_controls & form.bit() != 0
    }

    /// Has the primitive at `index` been rebound since compilation?
    #[inline]
    pub(crate) fn is_primitive_shadowed(&self, index: usize) -> bool {
        has_bit(&self.shadowed_primitives, index)
    }

    /// Whether the primitive `id` is what the name still has, and the registry
    /// what it had: `Running::enters`, for a helper of compiled code.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(crate) fn enters_primitive(&self, id: PrimitiveFnId) -> bool {
        let index = id.0 as usize;
        !(self.is_primitive_shadowed(index) || self.is_primitive_replaced(index))
    }

    /// Has a host replaced the primitive at `index`?
    fn is_primitive_replaced(&self, index: usize) -> bool {
        has_bit(&self.replaced_primitives, index)
    }

    /// Install all registered primitives into the global environment,
    /// ignoring import scoping — test scaffolding only, for VM unit tests
    /// that build a bare `VmState` with no library machinery to bootstrap
    /// from. Production setup (`VmBackend::with_fs`) deliberately skips this
    /// and lets `load_bootstrap()` define exactly the bootstrap libraries'
    /// exports; calling it there would reopen the hole where unimported names
    /// resolve (`import_set_is_enforced.rs`).
    ///
    /// Each primitive is stored as a `Procedure::Primitive` heap object so that
    /// `LoadGlobal` + `Call` can dispatch them via `call_primitive_proc`.
    pub fn install_primitives(&mut self) {
        let prims: Vec<_> = self
            .primitive_registry
            .primitives_indexed()
            .map(|(i, p)| (i, p.name, p.qualified_name(), p.arity.clone()))
            .collect();
        for (index, name, qualified_name, arity) in prims {
            let proc =
                Procedure::primitive(name, arity, Rc::from(qualified_name.as_str()), Some(index));
            let tv = self.heap.borrow().alloc_procedure(proc);
            NamespaceView::of(&self.globals).define(&self.heap, name, tv);
        }
    }

    /// Load a code object that makes no closure, outside any unit, and return
    /// its descriptor (#942). For the runtime's own stubs, which are never
    /// let go: the caller roots the descriptor in its slot on `VmState`. No
    /// stub calls a primitive by an instruction, so none is given entries
    /// ([`Self::enter_primitives`]).
    pub(super) fn load(&mut self, mut code: CodeObject) -> TaggedValue {
        debug_assert!(
            !code
                .instructions
                .iter()
                .any(|instr| matches!(instr, Instruction::MakeClosure { .. })),
            "a code object loaded alone makes a closure, of code not loaded with it"
        );
        assert_runnable(&code, 0);
        let id = self.next_code_id();
        code.id = id;
        self.store_loaded(code, id)
    }

    /// Put `code`, given its id, in its slot of the store as a member of the
    /// unit that runs from `unit`, and make its descriptor (#942), which
    /// takes its constants and its unit's link table (#943, #946), and owns
    /// an entry of the heap's code store holding the body, the body's one
    /// owner. Answers the descriptor, which nothing roots until its caller
    /// puts it where something does.
    ///
    /// The slot's address of the body is read from the descriptor, which
    /// took it from the pointer the store's entry keeps, never from the box
    /// before the store took it: a move of the box would retag it and leave
    /// an address taken earlier invalid (`heap/code_store.rs`'s module
    /// docs).
    fn store_loaded(&mut self, code: CodeObject, unit: CodeObjectId) -> TaggedValue {
        // The body alone goes into the store (#946): the constants and the
        // link table are the descriptor's.
        let CodeObject {
            body: code,
            constants,
            links,
        } = code;
        let id = code.id;
        // What its closures capture, which the descriptor counts for the
        // collector and the heap's closure accessors (5c.4, #1055).
        let num_free = code.num_free;
        let bytes = code.heap_bytes();
        let (desc, body) = {
            let heap = self.heap.borrow();
            let desc = heap.alloc_vm_code(
                Box::new(code),
                bytes,
                constants.into_boxed_slice(),
                id.0,
                links,
                num_free,
            );
            let parts = heap
                .vm_code_parts(desc)
                .expect("a descriptor just made owns its entry");
            (desc, parts.body.cast::<CodeBody>())
        };
        self.code_slots[id.index()] = Some(CodeSlot {
            id,
            desc,
            body,
            unit,
        });
        desc
    }

    /// Load what one compilation produced — `top`, and the code nested in it —
    /// as a unit, link it in `namespace`, and answer it with the id to run
    /// it from.
    ///
    /// Each code object is given a slot here, and the label the compiler
    /// named it by in its own id is replaced by that slot's id (#352). Each
    /// is given its descriptor too (#942), which holds its constants: a
    /// `MakeClosure` that names a member by its label names it from here by
    /// the index of that member's descriptor in its maker's constants, so
    /// each descriptor is made after the descriptors of the code it makes
    /// closures of (`post_order`). Every member
    /// holds the unit's one link table, as pass 5 made it, which is linked
    /// here in `namespace`, the one the unit was compiled in, before any
    /// read goes through it (`LinkTable::link_in`, #836): `LoadGlobal`,
    /// `StoreGlobal`, `Define` and a shadowed primitive's deoptimization read
    /// and write their globals through it, wherever the unit's frames run.
    /// A table with no names is linked too, and holds `namespace`.
    ///
    /// The unit is answered with its window open ([`LoadedUnit`]): until a
    /// frame holds its code or a closure names it, nothing roots its
    /// descriptors, and a collection would free them. [`execute`] and
    /// [`execute_nested`] close it once they have pushed
    /// the unit's frame, and `eval_closure` hands it on to the closure's
    /// caller (#836; `docs/GC_DESIGN.md` §7, the windows S1 and S2).
    ///
    /// Once it has run, [`VmState::release_unit_if_unescaped`] lets it go
    /// if nothing it ran made a closure of it or captured a frame of it
    /// (#338, #943); otherwise it lives while one of its descriptors is
    /// marked.
    ///
    /// `literals` is the compilation's literal pool, the only root of the
    /// heap words the code's constants copied until the descriptors hold
    /// them, which a collection traces (#869). It is taken here, and
    /// dropped once the descriptors hold the unit, so that no caller can let it
    /// go before its code is rooted, and none keeps it while the form runs
    /// (M2). Code whose constants hold no word a collection could free
    /// first comes with an empty pool.
    pub fn load_unit(
        &mut self,
        top: CodeObject,
        nested: Vec<CodeObject>,
        namespace: &Rc<Environment>,
        literals: LiteralPool,
    ) -> LoadedUnit {
        // Opened first, so that it covers the unit from the moment the store
        // holds it. One shared borrow of the heap, which no caller holds
        // across this call.
        let window = AssertNoGc::new(&self.heap);
        // The unit's expansion may have defined macros.
        self.tell_of_keywords();
        let ids: FxHashMap<CodeObjectId, CodeObjectId> = std::iter::once(&top)
            .chain(&nested)
            .map(|code| (code.id, self.next_code_id()))
            .collect();
        debug_assert_eq!(
            ids.len(),
            nested.len() + 1,
            "a unit names two of its code objects by one label"
        );
        let top_id = ids[&top.id];
        let members: Vec<CodeObjectId> = std::iter::once(top_id)
            .chain(nested.iter().map(|code| ids[&code.id]))
            .collect();
        let links = Rc::clone(&top.links);
        let maps_bytes = (top.register_roots.as_ref()).map_or(0, RegisterMaps::table_bytes);
        // The unit's escaped bit, which every member shares (#943).
        let escaped = crate::types::code_object::Escaped::default();
        // The descriptors, each made after the code it makes closures of
        // (PRD §9.7, "nested descriptors in constants"): a `MakeClosure`
        // names its child's descriptor by an index into the maker's
        // constants, so a descriptor is complete when it is made, and no
        // descriptor is readable before the ones it holds. Under the window,
        // which covers every descriptor until the top one is held by a frame
        // or a closure, and the nested ones by the top one's constants; an
        // allocation does not collect.
        let mut pending: FxHashMap<CodeObjectId, CodeObject> = std::iter::once(top)
            .chain(nested)
            .map(|code| (code.id, code))
            .collect();
        let mut descs: FxHashMap<CodeObjectId, TaggedValue> = FxHashMap::default();
        let top_label = *ids
            .iter()
            .find(|(_, id)| **id == top_id)
            .expect("the top code's label")
            .0;
        let order = post_order(&pending, top_label);
        for label in order {
            let mut code = pending.remove(&label).expect("each member once");
            code.id = ids[&label];
            debug_assert!(
                Rc::ptr_eq(&code.links, &links),
                "{:?} holds a link table of its own, not its unit's",
                code.id
            );
            let mut constants = std::mem::take(&mut code.constants);
            for instr in &mut code.body.instructions {
                if let Instruction::MakeClosure { code: operand, .. } = instr {
                    // The compiler returns the code of every lambda it
                    // compiled alongside the code that makes it, and
                    // `post_order` made its descriptor already.
                    let label = operand.as_label().expect("a MakeClosure loaded twice");
                    let child = descs.get(&label).copied();
                    debug_assert!(
                        child.is_some(),
                        "{:?} makes a closure of {label:?}, which was not compiled with it",
                        code.body.id
                    );
                    let child = child.unwrap_or(TaggedValue::FALSE);
                    // The child's descriptor as one of the maker's
                    // constants, once however many closures it makes of
                    // it. A descriptor is no literal, so no literal shares
                    // its index.
                    let k = match constants.iter().position(|&c| c == child) {
                        Some(k) => k,
                        None => {
                            constants.push(child);
                            constants.len() - 1
                        }
                    };
                    let k = ConstIdx::try_from(k).expect("more constants than a ConstIdx");
                    *operand = ClosureCode::constant(k);
                }
            }
            code.constants = constants;
            code.escaped = escaped.clone();
            assert_runnable(&code, links.names().len());
            self.enter_primitives(&mut code.body.instructions);
            let desc = self.store_loaded(code, top_id);
            // Bodies that the compiler made alone: the runtime's stubs, which
            // are loaded one by one (`load`), are never compiled.
            #[cfg(feature = "jit")]
            if let Some(jit) = &self.jit {
                jit.note_loaded(self.code_ref(desc).expect("a descriptor just made"));
            }
            descs.insert(label, desc);
        }
        let desc = descs[&top_label];
        // Under the window, which covers what the table links as well as
        // the unit: the store never traces a table (`CodeObject::links`).
        // Each name takes the heap's write step, which no caller holds
        // across this call.
        links.link_in(&self.heap, namespace);
        links.charge_unit(&self.heap.borrow(), maps_bytes);
        self.code_units.insert(
            top_id,
            CodeUnit {
                loaded: members.len(),
                members,
                escaped,
                entered_at: None,
            },
        );
        self.note_code_units();
        // The descriptors hold the unit's constants now, and the window
        // covers them until a frame or a closure does: the pool's words are
        // rooted without it (#869).
        drop(literals);
        LoadedUnit {
            id: top_id,
            desc,
            window,
        }
    }

    /// Write the number of units loaded to the heap's count, `(gc-stats)`'s
    /// `code-units` (#836), after the table of units has changed. It borrows
    /// the heap for the write alone, and none of its callers (`load_unit`,
    /// `release_unit_if_unescaped`, `absorb_dead_code`) holds a borrow of
    /// the heap across it.
    fn note_code_units(&self) {
        self.heap.borrow().set_code_units(self.code_units.len());
    }

    /// The id to give the next code loaded: an empty slot's, or a new slot's.
    fn next_code_id(&mut self) -> CodeObjectId {
        self.free_code_ids.pop().unwrap_or_else(|| {
            let slot = u32::try_from(self.code_slots.len())
                .expect("more than u32::MAX code objects loaded at once");
            self.code_slots.push(None);
            CodeObjectId::new(slot, 0)
        })
    }

    /// Let go of the unit loaded to run from `top`, whose form has finished,
    /// if it never escaped (#338, #943, `PRD/GC_PRD.md` §9.7): no
    /// `MakeClosure` of any of its members ran and no capture copied a frame
    /// of one, so once its form's frames are gone nothing can name one of
    /// its descriptors, and its code goes at once, with no collection. An
    /// escaped unit lives while one of its descriptors is marked, and the
    /// code-release hook lets it go after the collection that finds the last
    /// of them dead ([`Self::absorb_dead_code`]).
    ///
    /// Without this the VM kept the code and constants of every form it had
    /// run, about 600 bytes each, for as long as it lived (#338). It runs as
    /// each form finishes. The unit's descriptors stay, poisoned, until a
    /// sweep frees them (`Heap::release_vm_code`): a check build refuses one
    /// that marking reaches, since nothing may reference it.
    ///
    /// **A form's frames must be gone.** An error that leaves a nested run
    /// — a library body's form whose raise a handler of the program's
    /// re-raised, say — leaves the form's frames on the stack beneath the
    /// error's way out, until the stack is cut or cleared. Then the stack
    /// stands above where the unit's frame was pushed
    /// ([`Self::note_unit_entered`]), and the unit is taken as escaped: it
    /// lives while those frames, or anything else, mark one of its
    /// descriptors.
    pub fn release_unit_if_unescaped(&mut self, top: CodeObjectId) {
        // So that each slot names a live descriptor: what a sweep found dead
        // since the last absorption goes first.
        self.absorb_dead_code();
        let depth = self.execution.depth();
        let Some(unit) = self.code_units.get(&top) else {
            return;
        };
        if unit.escaped.get() {
            return;
        }
        if depth > unit.entered_at.unwrap_or(Depth::BASE) {
            unit.escaped.set();
            return;
        }
        let unit = self.code_units.remove(&top).expect("the unit just found");
        if cfg!(debug_assertions) {
            self.assert_no_frame_runs(&unit);
        }
        let released = self.release_unit(&unit);
        self.note_code_units();
        // Dropped with no heap borrow held: a body's or a table's drop may
        // drop a namespace (#836).
        drop(released);
    }

    /// After a collection: the code-release hook (#943, decision D10 on
    /// #782), which lets go of the code whose descriptors the collection
    /// found dead ([`Self::absorb_dead_code`]).
    ///
    /// The collection's pause includes this work: its time completes the
    /// collection's record (`GcController::finish_collection`, #648).
    ///
    /// The finish also settles L (#836). A unit's link table holds the
    /// namespace it was linked in, so a namespace whose last holder is a
    /// dead unit's table drops here, in the release, and gives its external
    /// bytes back after the sweep counted them live; the finish reads them
    /// again and arms the threshold from what is left. Left as the sweep
    /// set it, L counted every such namespace, and each collection of a
    /// loop that makes them came about 1.76 times further off than the one
    /// before. So the finish comes after the release, with no heap borrow
    /// held across either: the namespaces' drops give back through the
    /// shared account, and the finish borrows the heap itself. Every
    /// collection the VM runs comes here: `poll_slow`'s and
    /// `collect_if_pending`'s, through `maybe_collect`, and
    /// `collect_for_loader`'s and `collect_at_call`'s.
    fn after_collection(&mut self) {
        let started = std::time::Instant::now();
        self.absorb_dead_code();
        GcController::finish_collection(&self.gc, &self.heap, started.elapsed());
        // A collection: one of the three places the soft limit is armed
        // again (#907).
        self.rearm_stack_limit();
        // And an observation of the register stack, as a major is (#909):
        // the pages it has not reached since the one before go back to
        // the system. After the pause's accounting, as a decommit is.
        self.execution.observe_stack();
    }

    /// Record that the unit whose top code's descriptor is `desc` has its
    /// frame pushed on a stack `depth` deep, which its release finds the
    /// stack back at once the form has finished ([`Self::release_unit_if_unescaped`]).
    pub(super) fn note_unit_entered(&mut self, desc: TaggedValue, depth: Depth) {
        let id = self
            .heap
            .borrow()
            .vm_code_parts(desc)
            .map(|parts| parts.unit);
        let Some(slot) = id.and_then(|id| {
            self.code_slots
                .get(CodeObjectId(id).index())
                .copied()
                .flatten()
        }) else {
            return;
        };
        if let Some(unit) = self.code_units.get_mut(&slot.unit) {
            unit.entered_at = Some(depth);
        }
    }

    /// A debug build's check that no frame of the live stack runs a member
    /// of `unit`, which is about to be released as never escaped: its form
    /// has finished, so its frames are gone, and a frame that a continuation
    /// put back would have been copied by a capture, which escapes it.
    fn assert_no_frame_runs(&self, unit: &CodeUnit) {
        for frame in self.execution.frames() {
            let runs = unit.members.iter().any(|&id| {
                self.code_slots[id.index()]
                    .is_some_and(|slot| slot.id == id && slot.desc == frame.desc)
            });
            assert!(
                !runs,
                "a frame runs code of unit {:?}, which is released as never escaped (#943)",
                unit.members[0]
            );
        }
    }

    /// Have the compiled tier, if this machine is to have one, keep `cap` bytes
    /// of machine code at most, and no more than a 16th of the heap's limit.
    /// Before anything is compiled.
    #[cfg(feature = "jit")]
    pub(crate) fn start_compiled_tier(&mut self, cap: u64) {
        let most = cap.min(self.heap.borrow().heap_limit() as u64 / 16);
        self.jit = crate::jit::Jit::new(crate::jit::Switches::from_env(), most as usize);
    }

    /// Have another tier, or none, from here on: what is loaded and was compiled
    /// by the one before is interpreted, since its code goes with that.
    #[cfg(all(test, feature = "jit"))]
    pub(crate) fn replace_compiled_tier(&mut self, jit: Option<crate::jit::Jit>) {
        for slot in self.code_slots.iter().flatten() {
            // SAFETY: a slot's body, which is there while the slot names it.
            unsafe { &*slot.body }.tier.forget();
        }
        self.jit = jit;
    }

    /// Let go of the machine code of a body that is about to be dropped: of its
    /// unit, no frame is left, and nothing else names it.
    #[cfg(feature = "jit")]
    fn release_machine_code(&mut self, body: Option<&CodeBody>) {
        if let (Some(jit), Some(body)) = (&mut self.jit, body) {
            jit.release(body);
        }
    }

    /// Release each member of `unit` whose slot still holds it: take its
    /// body and its link table out of its descriptor, which is left
    /// poisoned (`Heap::release_vm_code`), and give its slot to later code.
    /// Answers what it took, for the caller to drop with no heap borrow
    /// held. A member the code-release hook let go already is passed over:
    /// its slot holds no code, or later code.
    fn release_unit(&mut self, unit: &CodeUnit) -> Vec<patina_core::heap::ReleasedCode> {
        let mut released = Vec::new();
        for &id in &unit.members {
            let Some(slot) = self.code_slots[id.index()] else {
                continue;
            };
            if slot.id != id {
                continue;
            }
            let taken = (self.heap.borrow()).release_vm_code(slot.desc, slot.body as *const ());
            debug_assert!(
                taken.is_some(),
                "{id:?}'s descriptor gave up its body before the release, unabsorbed"
            );
            #[cfg(feature = "jit")]
            self.release_machine_code(taken.as_ref().and_then(|taken| taken.body.downcast_ref()));
            released.extend(taken);
            self.code_slots[id.index()] = None;
            self.free_code_ids.extend(id.next_generation());
        }
        released
    }

    /// The code-release hook (#943, decision D10 on #782): take what the
    /// sweeps since the last call found dead out of the heap's code store —
    /// each freed descriptor's unit and body, and the link tables — empty
    /// each one's slot, give it to later code, and let go of each unit
    /// whose last member has gone; then drop the bodies and the tables,
    /// with no heap borrow held, since a table may hold the last reference
    /// to a namespace. Called after every collection, before its record is
    /// finished ([`Self::after_collection`]), and before every release. A
    /// body this machine did not load, another machine's on the same heap,
    /// is dropped and changes nothing here: each `VmState` has a heap of
    /// its own in production.
    fn absorb_dead_code(&mut self) {
        let dead = self.heap.borrow().take_dead_vm_code();
        if dead.is_empty() {
            return;
        }
        for (unit, body) in &dead.bodies {
            let id = CodeObjectId(*unit);
            let body = body.downcast_ref::<CodeBody>();
            debug_assert!(body.is_some(), "a code store body that is not the VM's");
            let held = (self.code_slots.get(id.index()).copied().flatten()).filter(|slot| {
                slot.id == id && body.is_some_and(|body| std::ptr::eq(slot.body, body))
            });
            let Some(slot) = held else {
                continue;
            };
            #[cfg(feature = "jit")]
            self.release_machine_code(body);
            self.code_slots[id.index()] = None;
            self.free_code_ids.extend(id.next_generation());
            if let Some(unit) = self.code_units.get_mut(&slot.unit) {
                unit.loaded -= 1;
                if unit.loaded == 0 {
                    self.code_units.remove(&slot.unit);
                }
            }
        }
        self.note_code_units();
        drop(dead);
    }

    /// The descriptor of the loaded code `id`.
    #[cfg(test)]
    pub(super) fn code_desc(&self, id: CodeObjectId) -> Result<TaggedValue, VmError> {
        (self.code_slots.get(id.index()).copied().flatten())
            .filter(|slot| slot.id == id)
            .map(|slot| slot.desc)
            .ok_or_else(|| missing_code_object(id))
    }

    /// Fetch a loaded `CodeObject` by id.
    #[cfg(test)]
    pub(super) fn code_object(&self, id: CodeObjectId) -> Result<CodeRef, VmError> {
        let desc = self.code_desc(id)?;
        self.code_ref(desc)
    }

    /// The link table of the loaded code `id`, which its descriptor holds
    /// and its body does not (#946).
    #[cfg(test)]
    pub(super) fn code_links(&self, id: CodeObjectId) -> Rc<LinkTable> {
        let desc = self.code_desc(id).expect("loaded");
        let heap = self.heap.borrow();
        heap.vm_code_links(desc)
            .expect("a loaded descriptor holds its table")
    }

    // ── Register helpers ───────────────────────────────────────────────────

    // For an instruction that goes on outside the dispatch loop: the loop
    // reads its top frame by address (`Running::get`, #1422). Inlined always,
    // or a register access is a call (PRD §1.6 finding 1).

    #[inline(always)]
    fn frame_base(&self) -> usize {
        self.execution
            .top_frame()
            .expect("no active frame")
            .register_base
    }

    #[inline(always)]
    pub(super) fn reg(&self, reg: u16) -> TaggedValue {
        self.reg_at(self.frame_base(), reg)
    }

    // The base-relative read for the dispatch loop: `base` is the top
    // frame's `register_base`, hoisted once per dispatch. Only instruction
    // arms that cannot push or pop a frame before the access may use it —
    // after a frame change the hoisted base addresses the wrong window. The
    // debug assert makes that rule machine-checked across the test suite.
    // The top frame's own writes are `ExecutionState::set_top`, under the
    // same rule (#904).
    //
    // The primitive-call arms are the exception that proves it: they hand the
    // hoisted base to a callee that *can* pop frames, because a higher-order
    // primitive re-enters the VM. They are safe only because
    // `exec_call_primitive` re-reads the depth before writing.

    #[inline(always)]
    pub(super) fn reg_at(&self, base: usize, reg: u16) -> TaggedValue {
        debug_assert_eq!(base, self.frame_base());
        let value = self.execution.registers().at(base + reg as usize);
        if GC_CHECK && value == TaggedValue::DEAD_SLOT {
            self.read_of_a_retired_register(0, reg, "as an instruction's operand");
        }
        value
    }

    /// The panic of a read of a register the last retirement filled with
    /// `DEAD_SLOT` (#625): its frame's liveness map, at the pc where a
    /// collection or a capture retired it, called a register dead that was
    /// still to be read. Or a register the push of its window filled with
    /// it, which the activation reads without having written (#714).
    /// `frame_from_top` names the reading frame (0 for the
    /// top one); the pc reported is the reading instruction's, the one its
    /// frame's `pc` is one past.
    #[cold]
    #[inline(never)]
    pub(super) fn read_of_a_retired_register(
        &self,
        frame_from_top: usize,
        reg: u16,
        how: &str,
    ) -> ! {
        let frame = self
            .execution
            .frames()
            .nth(frame_from_top)
            .expect("the reading frame is on the stack");
        // Asked for, not taken: a panic of its own would hide this one.
        let id = self
            .heap
            .try_borrow()
            .and_then(|heap| CodeRef::of(&heap, frame.desc).map(|code| code.id));
        let code = id.map_or_else(|| format!("{:?}", frame.desc), |id| id.to_string());
        retired_register(how, reg, frame.pc.saturating_sub(1), code)
    }

    /// Capture a full continuation of the machine as it stands, as
    /// `call/cc` does, delivering into `deliver_reg` of its top frame: its
    /// extents written into vectors (#944), and then its object
    /// ([`Self::alloc_vm_continuation`]). The caller holds an `AssertNoGc`
    /// over the call and up to where it stores or hands on the object: the
    /// extents are in Rust alone until the object holds them, and the
    /// object until it is stored.
    pub(super) fn capture_full(&mut self, deliver_reg: Reg) -> TaggedValue {
        let stack_reserve_open = self.stack_reserve_open();
        let head =
            self.execution
                .capture_full(&self.heap.borrow(), deliver_reg, stack_reserve_open);
        self.alloc_vm_continuation(head, CaptureFrames::Live(Depth::BASE), self.reentry.len())
    }

    /// Allocate a full VM continuation (#945): one heap object whose
    /// payload is `head`'s words, the first `boundaries` of the re-entry
    /// boundaries the machine is inside ([`Self::reentry`]), which are those the
    /// continuation is inside, and a copy of `frames`, which the heap
    /// copies from the stack straight into the object (5d.6, #1056),
    /// charged as heap bytes (D6 on #782), which the marker counts into L
    /// while the object lives.
    ///
    /// The copy's dead registers are cleared first, in the object, and
    /// with them the hole its `deliver_reg` names in its top frame
    /// (`gc_roots::retire_snapshot`, #906): every continuation has been
    /// through it. The same walk sets the escaped bit of each copied
    /// frame's unit (#943): a unit whose frame a continuation holds waits
    /// for the collection that finds its descriptors dead.
    ///
    /// The object returned is unrooted until the caller stores it, as are
    /// `head`'s extents until this makes the object: no *collecting* safe
    /// point may come between their allocation and the store. Allocation
    /// polls nowhere, so nothing here opens a window: the caller's covers
    /// the extents and the object. A caller that writes the object itself,
    /// or hands it to a jump, keeps its own `AssertNoGc` open until then
    /// (`CaptureComposable`; `abort_to_prompt` and `exit`, whose window the
    /// jump closes). `call/cc` hands it to its procedure instead, and a
    /// higher-order primitive may poll in a nested loop before storing it,
    /// so there the deferral rule covers it: a nested loop beneath a
    /// primitive (`apply_in`) has no driver, and cannot collect. The one
    /// nested loop that may, a load stub's lent load (#948), starts at
    /// dispatch level, never inside an instruction that holds the object.
    ///
    /// Until 4e.5 the snapshot went into a weak side table, under an id a
    /// handle object minted, and an `AssertNoGc` here kept a safe point from
    /// seeing one without the other.
    pub(super) fn alloc_vm_continuation(
        &mut self,
        head: VmContinuation,
        frames: CaptureFrames<'_>,
        boundaries: usize,
    ) -> TaggedValue {
        let (stack, base) = frames.words(&self.execution);
        let ids = (self.reentry[..boundaries].iter()).map(|b| count_word(b.id as usize));
        let at = FULL_HEAD_WORDS + ids.len();
        self.heap.borrow().alloc_vm_continuation(
            head.words(ids.len(), base),
            ids,
            stack,
            |heap, payload| {
                let copy = &payload[at..];
                debug_assert!(starts_at_a_bottom_frame(copy), "a copy of a whole stack");
                gc_roots::retire_snapshot(copy, base, Some(head.deliver_reg), heap);
            },
        )
    }

    /// Allocate a delimited VM continuation (#945): `head`'s words and a
    /// copy of `frames`, as [`Self::alloc_vm_continuation`] makes a full
    /// one, the copy's dead registers and its hole cleared alike.
    pub(super) fn alloc_vm_delimited_continuation(
        &mut self,
        head: VmDelimitedContinuation,
        frames: CaptureFrames<'_>,
    ) -> TaggedValue {
        let (stack, base) = frames.words(&self.execution);
        self.heap.borrow().alloc_vm_delimited_continuation(
            head.words(base),
            stack,
            |heap, payload| {
                let copy = &payload[DELIMITED_HEAD_WORDS..];
                make_bottom_frame(copy);
                gc_roots::retire_snapshot(copy, base, head.deliver_reg, heap);
                let (frames, registers) = copy_census_shape(copy, base);
                patina_core::census::capture_delimited(frames, registers);
            },
        )
    }

    /// The head of the full continuation `tv`, if it is one, read out of
    /// its words (#945). A copy: the caller holds it within the
    /// instruction, with `tv` rooted where it found it.
    pub(super) fn full_continuation(&self, tv: TaggedValue) -> Option<VmContinuation> {
        let heap = self.heap.borrow();
        heap.vm_continuation_words(tv).map(VmContinuation::read)
    }

    /// The head of the delimited continuation `tv`, if it is one, as
    /// [`Self::full_continuation`] reads a full one's.
    pub(super) fn delimited_continuation(
        &self,
        tv: TaggedValue,
    ) -> Option<VmDelimitedContinuation> {
        let heap = self.heap.borrow();
        heap.vm_delimited_continuation_words(tv)
            .map(VmDelimitedContinuation::read)
    }

    /// Whether a raise made here has a handler to go to.
    pub(super) fn has_handler(&self) -> bool {
        self.execution.handlers().has_handler(&self.heap.borrow())
    }

    /// A full continuation's arrival (#945): the stack, the extents and the
    /// re-entry boundaries of `target`, whose head is `cc`, read in its
    /// words in one borrow of the heap. Restores the stack and the extents
    /// ([`ExecutionState::restore`]), and answers how many of the boundaries
    /// now on the Rust stack the target was captured inside, a prefix of
    /// both stacks. Refused, with nothing replaced, where the stack does not fit
    /// the reservation.
    pub(super) fn arrive_full(
        &mut self,
        target: TaggedValue,
        cc: &VmContinuation,
    ) -> Result<usize, NoRoom> {
        let heap = self.heap.borrow();
        let words = heap
            .vm_continuation_words(target)
            .expect("an arrival's target is a full continuation");
        let kept = VmContinuation::reentry(words)
            .zip(&self.reentry)
            .take_while(|(captured, active)| *captured == active.id)
            .count();
        self.execution.restore(&heap, words, cc)?;
        Ok(kept)
    }

    /// The code the descriptor `desc` names, read from the heap: a stub's,
    /// or a unit's top code as it starts. An error for a word that names no
    /// descriptor whose body is held.
    pub(super) fn code_ref(&self, desc: TaggedValue) -> Result<CodeRef, VmError> {
        CodeRef::of(&self.heap.borrow(), desc).ok_or_else(|| VmError::Runtime {
            message: format!("{desc:?} names no loaded code"),
        })
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Library loading for eval primitives
// ─────────────────────────────────────────────────────────────────────────────

use crate::compiler::compile_with_qq_resolving;
use patina_frontend::Desugarer;
use patina_runtime::Library;
use patina_runtime::library_loader::{ImportSet, build_library};
use patina_runtime::library_registry::LibraryError;

/// The library `name`, where the machine's registry holds it loaded.
pub(super) fn loaded_library(state: &VmState, name: &[String]) -> Option<Library> {
    let registry = state.library_registry.as_ref()?;
    registry.borrow().get(name).cloned()
}

/// Load a Scheme library by name using the shared registries on `VmState`.
///
/// This mirrors `VmBackend::load_library()` but operates through the
/// `Rc<RefCell<...>>` registries stored on `VmState`, so it can be called
/// from `VmApplyContext` during eval primitive execution.
///
/// `lent` is the driver a load stub's `LoadLibraryAtCall` lent to the load it
/// started (#948): with it, the body's forms run on loops that may collect,
/// and so do the loads of the libraries it imports (step 1), and a read that
/// ran out of descriptors collects and parses again. Every other load passes
/// `None`, and is deferred where it is reached: beneath a primitive's
/// context, an expansion's `NoGcScope::cross`, or a nested loop's scope.
pub(super) fn vm_load_library(
    state: &mut VmState,
    name: &[String],
    mut lent: Option<&mut LentDriver>,
) -> Result<Library, LibraryError> {
    let library_registry = state
        .library_registry
        .as_ref()
        .ok_or_else(|| LibraryError::not_found(name))?
        .clone();
    let loader_registry = state
        .loader_registry
        .as_ref()
        .ok_or_else(|| LibraryError::not_found(name))?
        .clone();

    if let Some(library) = loaded_library(state, name) {
        return Ok(library);
    }

    // Circular dependency detection, ended on every way out (#436): a
    // failure left on the stack reads as a circular dependency to the next
    // import of the same library, which a program can make after catching the
    // first failure — `eval` of an `import` inside a `guard`, or `environment`.
    let loading = LibraryRegistry::begin_loading_scoped(
        &library_registry,
        name,
        patina_core::ThreadId::PRIMORDIAL,
    )?;

    let search_paths: Vec<std::path::PathBuf> = library_registry.borrow().search_paths().to_vec();
    let heap = state.heap.clone();

    // Try simple (Rust) loaders first
    let rust_result = {
        let loaders = loader_registry.borrow();
        loaders.try_simple_load_with_heap(name, &search_paths, &heap)?
    };

    let lib = if let Some(lib) = rust_result {
        lib
    } else {
        // Try evaluating (Scheme .sld) loaders
        let instance = Rc::clone(heap.borrow().instance());
        let can_load_library = |lib_name: &[String]| {
            patina_frontend::cond_expand::library_available(&instance, lib_name)
        };
        let parse = || {
            let loaders = loader_registry.borrow();
            loaders.try_parse_with_heap_and_library_checker(
                name,
                &search_paths,
                &heap,
                &can_load_library,
            )
        };

        // A read that ran out of descriptors (#783). With a lent driver the
        // load may collect, and does, as the backend's loader does, then
        // parses again; nothing in this frame is a heap value then, the
        // parse's being garbage until it returns. Every other load is
        // deferred where it is reached: the collection is posted and
        // counted, and the failure stands.
        let parsed = match lent.as_deref_mut() {
            Some(lent) => patina_runtime::library_loader::parse_again_after_collecting(
                || collect_for_lent_loader(state, lent),
                parse,
            ),
            None => {
                let parsed = parse();
                if let Err(LibraryError::OutOfDescriptors(_)) = &parsed {
                    GcController::post_at_call(&heap, AtCall::Asked(CollectKind::Major));
                }
                parsed
            }
        };

        match parsed? {
            Some(parsed) => vm_evaluate_parsed_library(state, parsed, &loading, lent)?,
            None => return Err(LibraryError::not_found_in(name, &search_paths)),
        }
    };

    // End loading tracking
    drop(loading);

    // Register the library
    let _ = library_registry.borrow_mut().register(lib);

    // Return from registry
    library_registry
        .borrow()
        .get(name)
        .cloned()
        .ok_or_else(|| LibraryError::not_found(name))
}

/// The collection a library read that ran out of descriptors asks for in a
/// load with a lent driver (#783, #948): [`collect_for_loader`]'s, with the
/// lent driver, outside any loop. Below depth 0 it is posted and counted.
fn collect_for_lent_loader(state: &mut VmState, lent: &mut LentDriver) -> bool {
    let collected = GcController::collect_at_call(
        &state.gc,
        lent.driver_mut(),
        AtCall::Asked(CollectKind::Major),
        |collect| collect(&[&*state]),
    );
    if collected {
        state.after_collection();
    }
    collected
}

/// Evaluate a parsed library (.sld file) using the VM.
///
/// Mirrors `VmBackend::evaluate_parsed_library()`, for the loads running
/// code asks for (`environment` and the R5RS environments, `eval`, `load`).
/// The body and `lib_env` go into `loading`'s registry entry first
/// ([`ParsedLibrary::hand_to`]), which roots them until the load ends (#677),
/// on every path, so that the one load that may collect, the one a load
/// stub's `LoadLibraryAtCall` started with the driver it lent (`lent`,
/// #948), runs each body form on a loop that may collect
/// ([`execute_lent`]), and loads the libraries it imports with the driver
/// too. Every other load runs its forms on nested entries with no driver
/// (`execute_nested`), deferred where it is reached: beneath a primitive's
/// context, an expansion's `NoGcScope::cross`, or a nested loop's scope.
///
/// Instead of creating a temporary VmState, we execute body expressions
/// directly in the main state, each linked in the library's environment and
/// run with no closure, `state.globals` left the program's (#823). This
/// ensures continuations, code objects, and closures all live in the single
/// real execution context.
///
/// [`ParsedLibrary::hand_to`]: patina_runtime::library_loader::ParsedLibrary::hand_to
fn vm_evaluate_parsed_library(
    state: &mut VmState,
    parsed: patina_runtime::library_loader::ParsedLibrary,
    loading: &patina_runtime::library_registry::Loading,
    mut lent: Option<&mut LentDriver>,
) -> Result<Library, LibraryError> {
    let lib_env = Rc::new(Environment::with_heap(&state.heap));
    let declarations = parsed.hand_to(loading, &lib_env);

    // Step 1: Resolve imports into lib_env
    for import_set in &declarations.imports {
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][stub-lent][rooted] holds `lib_env` and the body across each \
                      import's load, which this load's registry entry roots (#677); the \
                      declarations hold no value. With the driver a load stub's \
                      `LoadLibraryAtCall` lent (#948) the import's load may collect; without one \
                      it is deferred where this load is reached"
        )]
        vm_process_import_set(state, import_set, &lib_env, lent.as_deref_mut())?;
    }

    // Step 2: compile and execute each body expression in the main VmState,
    // its unit linked in lib_env: its frames read and define the library's
    // bindings through the unit's table, even when a continuation resumes
    // them after the load (#779, #836), and run with no closure; the
    // closures they make read it through the same unit's table, so no
    // seeding or merge is needed. `state.globals` stays the program's
    // environment, which `interaction-environment` answers during the load
    // as after it (#823).

    // A relative `include` in the body resolves beside the `.sld` — the same
    // rule as the backend's loader; a library must not load or fail
    // depending on which door it came through.
    let source = declarations.source.as_deref();
    let desugarer = Desugarer::with_env(lib_env.clone())
        .with_fs(state.fs.clone())
        .for_library(source);
    let shared_heap = state.heap.clone();

    let mut run = |state: &mut VmState| -> Result<(), LibraryError> {
        loop {
            collect_ahead_of_form(state, lent.as_deref_mut());
            let Some(form) = loading.next_form() else {
                break;
            };
            // The form's literals, rooted until its code is loaded (#705,
            // #869).
            let literals = patina_core::LiteralPool::new(&shared_heap.borrow());
            #[expect(
                clippy::disallowed_methods,
                reason = "[cx] the import callback loads libraries during the expansion, which \
                          holds the form and the partial expansion: values of the context the \
                          expansion runs in (`NoGcScope::cross`), beneath which nothing collects; \
                          the callback lends no driver (point C, deferred for good)"
            )]
            let core_expr = patina_core::NoGcScope::cross(&shared_heap, [form], |cx, [form]| {
                desugarer.desugar_with_imports(
                    form,
                    cx,
                    &literals,
                    |set, env| vm_process_import_set(state, set, env, None),
                    |e| {
                        patina_runtime::LibraryError::processing(
                            source,
                            format!("desugar error: {e}"),
                            e.diagnostic(),
                        )
                        .at_opt(e.source_location().cloned())
                    },
                )
            });
            state.tell_of_keywords();
            let core_expr = core_expr?;

            let (top, nested) = compile_with_qq_resolving(
                &core_expr,
                &literals,
                &shared_heap,
                &lib_env,
                &state.primitive_registry,
            )
            .map_err(|e| {
                patina_runtime::LibraryError::processing(
                    source,
                    format!("compile error: {}", e),
                    e.diagnostic(),
                )
            })?;
            drop(core_expr);

            // Each form runs on a loop of its own, in the re-entry boundary the
            // load is made across: a raise in it can reach a handler of the
            // program's, and one that escapes (a `guard` around the `eval` or
            // `environment` that loads the library) leaves the boundary, and
            // the loop answers the sentinel. The rest of the body must not run
            // then, and the library must not be registered or its exports
            // bound.
            //
            // The forms share the boundary, with those of the libraries this one
            // imports: a continuation captured in an earlier one and invoked in a
            // later one is inside it still, and the earlier form's return is the
            // later one's, after which the body goes on. chibi and Gauche do the
            // same for the forms of a file that `load` loads.
            // The pool goes with the load, once the store holds the
            // literals' words, before the form runs (#869, M2).
            let unit = state.load_unit(top, nested, &lib_env, literals);
            let top_id = unit.id();
            let returns_into = register_after_the_load(state);
            #[expect(
                clippy::disallowed_methods,
                reason = "[may-collect][stub-lent][rooted] holds `lib_env` and the body's later \
                          forms across the form's run, which this load's registry entry roots \
                          (#677). The program's environment is the machine's `globals`, which it \
                          traces; the form's constants are in its descriptor, which its frame \
                          roots (#942), and the records the code uses are held by its unit, which \
                          its frame, a marked closure or the running code reports. With the \
                          driver a load stub's `LoadLibraryAtCall` lent the run may collect \
                          (`execute_lent`, #948); without one it is a nested entry \
                          (`execute_nested`), deferred where this load is reached"
            )]
            let run = |state: &mut VmState, returns_into| match lent.as_deref_mut() {
                Some(lent) => execute_lent(state, unit, returns_into, lent),
                None => execute_nested(state, unit, returns_into),
            };
            let result = match returns_into {
                Some(register) => run(state, register),
                None => above_callback_frame(state, |s| run(s, callback_step::VALUE)),
            };
            state.release_unit_if_unescaped(top_id);

            result.map_err(|e| {
                patina_runtime::LibraryError::processing(
                    source,
                    format!("runtime error: {}", e),
                    e.diagnostic(),
                )
                .at_opt(e.source_location().cloned())
            })?;
        }
        Ok(())
    };
    run(state)?;

    // Step 3: Assemble the library and resolve its exports
    build_library(&state.heap, declarations, lib_env)
}

/// Resolve an import set into the given environment, its library loaded
/// with `lent`, the driver a load stub's `LoadLibraryAtCall` lent, where the
/// caller has one ([`vm_load_library`], #948).
pub(crate) fn vm_process_import_set(
    state: &mut VmState,
    import_set: &ImportSet,
    lib_env: &Rc<Environment>,
    lent: Option<&mut LentDriver>,
) -> Result<(), LibraryError> {
    #[expect(
        clippy::disallowed_methods,
        reason = "[may-collect][stub-lent][holds-nothing] holds nothing of its own: `lib_env` is \
                  the caller's, and its call site gives the reason. With the driver a load stub's \
                  `LoadLibraryAtCall` lent (#948) the load may collect"
    )]
    let library = patina_core::walk::ensure_sufficient_stack(|| {
        vm_load_library(state, import_set.library_name(), lent)
    })?;
    for binding in import_set.resolve_bindings(library.export_names()) {
        let (name, export) = binding?;
        import_export(state, lib_env, name, &library, &export);
    }
    Ok(())
}

/// Evaluate a datum expression in the given environment using the VM.
///
/// `VmApplyContext::eval_expr`: for a caller with no frame to run the code
/// in, which runs a resumable primitive's `Step::Eval` synchronously, or a
/// host's primitive that evaluates from Rust. The `eval` primitive itself
/// has its datum run as a frame ([`eval_closure`], #477), since a
/// continuation cannot carry this Rust frame: code resumed once the primitive
/// has returned has nobody to return to, as a callback has not, and its
/// return is refused, in the frame the caller put under this for it
/// (`above_callback_frame`, #972, #981). `outside` is the depth under that frame: a
/// prompt that an `after` thunk opens as its last call is at the frame's own, and is
/// inside the boundaries (#1618). Executes in the main VmState
/// using `execute_nested` (which respects the current frame depth), in a
/// frame with no closure, its unit linked in `env`; the machine's own
/// `globals` stay the program's environment (#823). `env` is a namespace: a
/// frame is refused before anything runs ([`compile_for_eval`], #853).
pub(super) fn vm_eval_expr(
    state: &mut VmState,
    call: &PrimitiveCall,
    outside: Depth,
    expr: TaggedValue,
    env: &Rc<Environment>,
) -> Result<std::thread::Result<TaggedValue>, VmError> {
    // Two boundaries, one after the other: the libraries that the expansion
    // imports run their bodies in the first, and a form of theirs that is
    // brought back in the second is not `expr` returning. What failed in either
    // leaves its extents there.
    #[expect(
        clippy::disallowed_methods,
        reason = "[holds-nothing][no-driver] holds nothing: `expr` moves into the compile, which \
                  expands it, and loads the libraries it imports, beneath the expansion's \
                  `NoGcScope::cross`; `env` is the caller's. The one caller of \
                  `VmApplyContext::eval_expr` in the workspace, `run_synchronously`, is one this \
                  machine never reaches; a host's higher-order primitive that calls it holds \
                  values of its context, beneath which nothing collects"
    )]
    let compiled = across_reentry(state, outside, |s| {
        leaving_on_failure(s, call, |s| compile_for_eval(s, expr, env))
    });
    let (top, nested, literals) = match compiled.map_err(Reentry::into_vm_error)? {
        Ok(compiled) => compiled,
        Err(panic) => return Ok(Err(panic)),
    };

    // Execute in the main state, which keeps continuations and code objects
    // valid. This holds nothing of its own across the run, wherever it is
    // reached from: the pool goes with the load (#869).
    let unit = state.load_unit(top, nested, env, literals);
    let top_id = unit.id();
    #[expect(
        clippy::disallowed_methods,
        reason = "[holds-nothing][no-driver] holds nothing of its own: the unit's constants are in \
                  its descriptor, which its frame roots (#942); `env` is the caller's, and the \
                  records the code uses are held by its unit, which its frame, a marked closure or \
                  the running code reports. The run is a nested entry: `execute_nested` passes no \
                  driver, so its loop opens a `NoGcScope` and hides the dispatching loop's driver, \
                  and its one caller, `VmApplyContext::eval_expr`, runs beneath a primitive's `Cx`"
    )]
    let result = across_reentry(state, outside, |s| {
        leaving_on_failure(s, call, |s| execute_nested(s, unit, callback_step::VALUE))
    })
    .map_err(Reentry::into_vm_error);
    state.release_unit_if_unescaped(top_id);
    result
}

/// Expand and compile the datum `expr` in `env`, as `eval` does.
///
/// An `import` is done here, into `env`, as the tree-walker's `eval` and the
/// backend's top level do it, and what is compiled is its value, unspecified:
/// the compiler has nothing to make of an import, and compiled one to
/// nothing, so an `import` that `eval` or `load` evaluated imported nothing
/// (#482).
///
/// `env` must be a namespace, as the one a handle holds is at the backend's
/// top level (#831, #835). A frame reaches here only from a host: through an
/// environment specifier it made over one, which Scheme `eval` and `load`
/// hand on in their `Step::Eval`; in a `Step::Eval` its own resumable
/// primitive answers ([`eval_closure`]); or through `ApplyContext::eval_expr`
/// from its primitive ([`vm_eval_expr`]). Every specifier and `Step::Eval`
/// the workspace makes holds a namespace. The kind is asked first, before
/// the expander runs or any import binds, and a frame answers a `Runtime`
/// error naming it ([`frame_refusal`], #853), which the dispatch loop hands to the program's handlers as it does this
/// function's other errors, so a `guard` around the call catches it. The
/// tree-walker evaluates in such a frame by name.
///
/// What runs before this is the caller's, and the check does not cover it.
/// For an immutable specifier, `eval` and `load` expand the datum in `env` on
/// either backend before the machine is handed it, and refuse one that defines
/// or imports something there with an error of their own, which leaves nothing
/// bound (`refuse_definitions` in patina-primitives, #855). A `load` of a file
/// with no forms hands the machine nothing to compile, and answers without a
/// refusal.
///
/// # State contract
///
/// Reads the environment and registry; runs the expander, which may load
/// libraries, and for an `import` loads its libraries and binds their
/// exports in `env`. Loading a library runs its body, so this is a re-entry
/// into the machine: its callers cross it as a boundary (`across_reentry`).
/// Leaves no code of its own loaded and no frame pushed. A frame refused
/// reads only its kind.
///
/// Answers the code with the datum's literal pool, which roots the words of
/// the code's constants until the caller has loaded it: the caller hands
/// the pool to `load_unit`, which drops it once the store holds the code
/// (#869).
fn compile_for_eval(
    state: &mut VmState,
    expr: TaggedValue,
    env: &Rc<Environment>,
) -> Result<(CodeObject, Vec<CodeObject>, patina_core::LiteralPool), VmError> {
    if let Some(kind) = env.frame_kind() {
        return Err(VmError::Runtime {
            message: frame_refusal(kind),
        });
    }
    let desugarer = Desugarer::with_env(env.clone()).with_fs(state.fs.clone());
    let heap = state.heap.clone();
    // The datum's literals, rooted until the code holding them is loaded:
    // answered with the code, for the caller to hand to its load (#705,
    // #869).
    let literals = patina_core::LiteralPool::new(&heap.borrow());

    #[expect(
        clippy::disallowed_methods,
        reason = "[cx] the import callback loads libraries during the expansion, which holds the \
                  datum and the partial expansion: values of the context the expansion runs in \
                  (`NoGcScope::cross`), beneath which nothing collects"
    )]
    let core_expr = patina_core::NoGcScope::cross(&heap, [expr], |cx, [form]| {
        desugarer.desugar_with_imports(
            form,
            cx,
            &literals,
            |set, env| {
                vm_process_import_set(state, set, env, None).map_err(|e| {
                    VmError::Runtime {
                        message: e.to_string(),
                    }
                    .with_diagnostic(e.diagnostic())
                    .at_opt(e.source_location().cloned())
                })
            },
            |e| {
                VmError::Runtime {
                    message: format!("eval: desugar error: {e}"),
                }
                .with_diagnostic(e.diagnostic())
                .at_opt(e.source_location().cloned())
            },
        )
    });
    state.tell_of_keywords();
    let core_expr = core_expr?;

    let (top, nested) =
        compile_with_qq_resolving(&core_expr, &literals, &heap, env, &state.primitive_registry)
            .map_err(|e| {
                VmError::Runtime {
                    message: format!("eval: compile error: {}", e),
                }
                .with_diagnostic(e.diagnostic())
            })?;
    Ok((top, nested, literals))
}

/// The datum `expr`, compiled and linked in `env`, as the unit a resumable
/// primitive's `Step::Eval` has its stub frame enter (#477): its top code's
/// descriptor, which the stub calls with no closure, as a frame of
/// top-level code is run (decision D4 on #782, #943). No closure is made,
/// so evaluating a datum does not escape its unit: the stub releases it
/// when the call has returned, unless the code made a closure or a capture
/// copied one of its frames (`resume_primitive`). Its frames read and
/// define `env`'s globals through its unit's table, as any unit's do, so
/// nothing is swapped. `env` is a namespace: a frame, which only a host's
/// specifier or `Step::Eval` can name here, is refused before anything
/// runs ([`compile_for_eval`], #853).
///
/// # State contract
///
/// Loads the compiled unit; pushes no frame, allocates no closure and runs
/// no Scheme code. Answers the descriptor with the unit's window still open
/// ([`EvalCallee`]): nothing roots the descriptor until the caller writes it
/// into the stub frame's `CALLEE` register, and the window covers it to
/// there.
pub(super) fn eval_closure(
    state: &mut VmState,
    expr: TaggedValue,
    env: &Rc<Environment>,
) -> Result<EvalCallee, VmError> {
    let (top, nested, literals) = compile_for_eval(state, expr, env)?;
    // The pool goes with the load (#869).
    let (desc, window) = state.load_unit(top, nested, env, literals).into_parts();
    Ok(EvalCallee {
        callee: desc,
        window,
    })
}

/// What [`eval_closure`] answers: the unit's top code descriptor, and the
/// window over it (#836; `docs/GC_DESIGN.md` §7, the window S2). The
/// descriptor is a Rust local, which nothing roots, from its load until
/// `set_suspension` writes it into the stub frame's `CALLEE` register, so
/// the unit's window, opened by `load_unit`, stays open to that write:
/// carried here across `across_reentry`, then in `StubWork::Call`'s `eval`,
/// and dropped after the write.
pub(super) struct EvalCallee {
    pub(super) callee: TaggedValue,
    pub(super) window: AssertNoGc,
}

// ─────────────────────────────────────────────────────────────────────────────
// Execution loop
// ─────────────────────────────────────────────────────────────────────────────

/// The labels of a unit's code, each after every code it makes closures
/// of, from `top` (#942): the order `load_unit` makes descriptors in. A
/// member no `MakeClosure` reaches from `top` is walked after, from itself,
/// so that it too comes after the code it makes closures of (appended as
/// it was met, such a member's own `MakeClosure` of a member not yet made
/// would find no descriptor, and a debug build would refuse the unit).
fn post_order(
    pending: &FxHashMap<CodeObjectId, CodeObject>,
    top: CodeObjectId,
) -> Vec<CodeObjectId> {
    let mut order = Vec::with_capacity(pending.len());
    let mut seen = rustc_hash::FxHashSet::default();
    // `top` first, then every member, each a root of its own walk; a
    // member already placed is passed over.
    for root in std::iter::once(top).chain(pending.keys().copied()) {
        // An explicit stack, (label, children visited): a unit nests as
        // deep as its lambdas do.
        let mut stack = vec![(root, false)];
        while let Some((label, expanded)) = stack.pop() {
            if expanded {
                order.push(label);
                continue;
            }
            if !seen.insert(label) {
                continue;
            }
            stack.push((label, true));
            if let Some(code) = pending.get(&label) {
                for instr in &code.instructions {
                    if let Instruction::MakeClosure { code, .. } = instr
                        && let Some(child) = code.as_label()
                        && !seen.contains(&child)
                        && pending.contains_key(&child)
                    {
                        stack.push((child, false));
                    }
                }
            }
        }
    }
    order
}

/// Set bit `index` of the bitset `bits`, which grows to hold it.
fn set_bit(bits: &mut Vec<u64>, index: usize) {
    let word = index / 64;
    if word >= bits.len() {
        bits.resize(word + 1, 0);
    }
    bits[word] |= 1 << (index % 64);
}

/// Whether bit `index` of the bitset `bits` is set.
#[inline]
fn has_bit(bits: &[u64], index: usize) -> bool {
    (bits.get(index / 64)).is_some_and(|word| word & (1 << (index % 64)) != 0)
}

/// Refuse code that the machine cannot run as it runs code, with no more
/// checks: [`check_operands`]' rules, for a unit whose link table has `names`
/// names; and code whose pcs a frame's header cannot hold (#908, decision A3
/// on #782): a pc is 29 bits of the header's `meta` word, so a code object
/// has fewer than 2²⁹ instructions, the pc one past its last among them.
/// Checked where code is loaded, once, and not where a pc is written. No
/// compiler output comes near it: that many instructions are 20 GiB.
fn assert_runnable(code: &CodeObject, names: usize) {
    check_operands(code, code.constants.len(), names);
    assert!(
        code.instructions.len() < crate::types::frame_stack::MAX_INSTRUCTIONS,
        "a code object of {} instructions: a frame's pc is below {}",
        code.instructions.len(),
        crate::types::frame_stack::MAX_INSTRUCTIONS
    );
}

/// Outlined error constructor for a `code_object` miss — `#[cold]` keeps the
/// formatting machinery out of the callers that inline the lookup.
#[cfg(test)]
#[cold]
#[inline(never)]
fn missing_code_object(id: CodeObjectId) -> VmError {
    VmError::Runtime {
        message: format!("missing CodeObject {id:?}"),
    }
}

/// Execute the unit `unit`, which [`VmState::load_unit`] loaded, in
/// `state`, with no arguments. Returns the value in register 0 of the top
/// frame on completion.
///
/// This is the primary entry point for running a compiled top-level
/// expression, the one driver entry for code compiled and linked in any
/// namespace: the program's, a host namespace (#620, #835), or a library's,
/// for a body form the backend's loader runs (#779). Its frames read and
/// define their namespace's bindings through the unit's table, and so do
/// the closures they make, whose units share it (#836); the frame runs no
/// closure ([`push_top_frame`]). The unit's window closes once its frame
/// holds its code, before the run takes the driver and polls.
pub fn execute(state: &mut VmState, unit: LoadedUnit) -> Result<TaggedValue, VmError> {
    // The run starts on an empty stack, so its return ends the run and writes
    // no register; a test that puts a frame below reads register 0.
    push_top_frame(state, unit, 0)?;
    run_top_frame(state)
}

/// Push the frame that runs `unit`, with no arguments and no closure
/// (`CallFrame::NO_CLOSURE`): [`execute`]'s frame, and
/// [`execute_nested`]'s. The loop that runs it ends at its return and takes
/// the value; `return_reg` says where that goes in the frame below if a
/// continuation brings the frame back once the loop is gone. Top-level code
/// has no free variables, and reads and defines through its unit's link
/// table, linked in the namespace it was compiled in, wherever a continuation
/// that captured the frame resumes it (#779, #836). The frame holds the
/// unit's code, so the unit is let go once nothing needs it (#338), and a
/// continuation that captured the frame keeps it, its table with it.
///
/// # State contract
///
/// Pushes one frame; allocates nothing and runs no Scheme code. Closes the
/// unit's window (the window S1, `docs/GC_DESIGN.md` §7) once the frame
/// holds the unit's code, which the frame then reports by its id.
fn push_top_frame(state: &mut VmState, unit: LoadedUnit, return_reg: Reg) -> Result<(), VmError> {
    let (desc, window) = unit.into_parts();
    let code = state.code_ref(desc)?;
    poll_in_window(state, switches::poll_before_frame_push());
    let depth = state.execution.depth();
    state.push_frame(code, CallFrame::NO_CLOSURE, return_reg)?;
    state.note_unit_entered(desc, depth);
    drop(window);
    Ok(())
}

/// A positive control's poll at the last point a load window covers (#836;
/// `docs/GC_DESIGN.md` §7, the windows S1 and S2): with `on`, a switch of
/// `test_support::PollInWindow`, the check every poll makes first (#864).
/// In a check build it panics while the window is open, which is what the
/// window is there for; a window closed early lets it pass, and the
/// control fails. Without `test-support` `on` is a constant `false`, and
/// this folds away.
#[inline(always)]
pub(super) fn poll_in_window(state: &VmState, on: bool) {
    if on {
        state.assert_no_gc.assert_none_open();
    }
}

/// Run the frame [`execute`] pushed until the stack is empty, and clear what the
/// run leaves behind.
///
/// An error that nothing handled abandons the form, and so does a panic, a host's
/// primitive's say. The extents it was in are left as a jump leaves them, by the
/// rules `patina_runtime::abandoned_form` states for both backends. Then the error
/// is answered, or the panic goes on to the host, which may catch it and evaluate
/// again (#1459).
fn run_top_frame(state: &mut VmState) -> Result<TaggedValue, VmError> {
    let mut abandoned = None;
    let mut panicked = None;
    let result = loop {
        let stopped = match run_to_empty_stack(state) {
            Ok(Ok(value)) => break Ok(value),
            Ok(Err(error)) => {
                // The runner that reports the error must still end the process
                // if it interrupted an `exit`, which the frames say.
                let exit = super::control::interrupted_exit(state, 0);
                AbandonedForm::record(&mut abandoned, error, exit).stopped()
            }
            Err(panic) => {
                let again = panicked.is_some();
                panicked.get_or_insert(panic);
                again
            }
        };
        abandon_frames(state);
        if stopped || state.execution.winds().is_empty() {
            break Ok(TaggedValue::UNSPECIFIED);
        }
        state.form_abandoned = true;
        if let Err(error) = super::control::leave_every_extent(state) {
            break Err(error);
        }
    };
    state.form_abandoned = false;
    // Empty already, but for the extents of a form that was stopped.
    state.execution.clear();
    if let Some(panic) = panicked {
        resume_unwind(panic);
    }
    match abandoned {
        None => result,
        Some(form) => Err(match form.into_report() {
            (error, Some(diagnostic)) => error.with_diagnostic(diagnostic),
            (error, None) => error,
        }),
    }
}

/// One run of [`run_top_frame`]: of the form, or of what is left to run once an
/// error or a panic has abandoned it. The outer `Err` is a panic's payload.
///
/// A panic is caught here and where it leaves a primitive's call back
/// ([`leaving_on_failure`]), so everything inside the two may leave the machine as the
/// panic found it: what a nested loop or a load would have put back on its way out
/// goes there with the frames.
fn run_to_empty_stack(state: &mut VmState) -> std::thread::Result<Result<TaggedValue, VmError>> {
    // The driver entry (#702): the run takes the carrier's driver and may
    // collect, unless a run further out holds it, beneath which it is nested.
    let driver = GcDriver::acquire(&state.heap);
    let outermost = driver.is_some();
    #[expect(
        clippy::disallowed_methods,
        reason = "[may-collect][machine] the state is in the machine: the frame the caller pushed \
                  is the run's root, and this frame holds nothing"
    )]
    let result = catch_unwind(AssertUnwindSafe(|| {
        run_loop_until(
            state,
            Depth::BASE,
            driver.map_or(LoopDriver::Nested, LoopDriver::Entry),
        )
    }));
    if result.is_err() {
        // Back to the carrier.
        state.driver = None;
        state.reentry.clear();
    }
    // Where the outermost loop returns, an interrupt posted during the
    // form's last returns, which pass no poll, stops this form rather than
    // the next one (#700, #701). Its handlers have gone with it.
    let result = match result {
        Ok(Ok(_)) if outermost && state.mutator.poll_due() && state.mutator.take_signal() => {
            Ok(Err(VmError::Interrupt))
        }
        result => result,
    };
    // Nothing is left to resume, and nothing parked is mistaken for in flight
    // when the next form runs.
    state.pending_escape = None;
    state.reentry_kept = None;
    // A load's outcome is taken by the instruction after the one that left
    // it; one an error stopped between them goes with the form.
    state.pending_load = None;
    // The form has ended, or has returned from what ran since: with the stack
    // empty, the soft limit is armed again whatever the form left open (#907).
    state.rearm_stack_limit();
    result
}

/// Drop the frames an error or a panic abandoned, with the handlers and prompts in
/// effect in them, and keep the wind records, whose extents are still to be left.
///
/// None of the frames can be resumed, and the next `execute` runs "until the
/// frame stack is empty": left in place, they would be where that next form
/// *returns to*, and a REPL or a script run with `-k` would run them after it,
/// re-reporting the old error. They go before the `after` thunks run rather than
/// under them, so that a thunk finds room on a stack that ran out, and a full
/// heap has let go of what only the frames held.
fn abandon_frames(state: &mut VmState) {
    state.execution.abandon_frames();
    state.rearm_stack_limit();
}

/// Execute a loaded unit in the **current** `VmState`, returning to the
/// caller's frame depth. Unlike `execute` (which always runs until the
/// frame stack is empty), this variant is safe to call when the state
/// already has in-flight frames (e.g. during library loading from `eval`).
/// Its frames read and define the bindings of the namespace the unit was
/// linked in through the unit's table wherever they are resumed (#779,
/// #836), in a frame with no closure ([`push_top_frame`]), as `execute`'s.
/// `return_reg` is where the frame returns if it is resumed once this run is
/// over.
pub(super) fn execute_nested(
    state: &mut VmState,
    unit: LoadedUnit,
    return_reg: Reg,
) -> Result<TaggedValue, VmError> {
    let depth_before = state.execution.depth();
    push_top_frame(state, unit, return_reg)?;

    // A nested entry: no driver, so the run never collects (#702).
    #[expect(
        clippy::disallowed_methods,
        reason = "[machine][no-driver] the state is in the machine: the frame it pushed is the \
                  run's root, and this frame holds nothing. Its loop gets no driver, so it opens a \
                  `NoGcScope` for its extent, which its callers' reasons rest on (a library body \
                  the machine's loader runs, `vm_eval_expr`)"
    )]
    let result = run_loop_until(state, depth_before, LoopDriver::Nested);
    result
}

/// [`execute_nested`] for a body form of a load a load stub's
/// `LoadLibraryAtCall` started: its loop runs with the driver that
/// instruction lent (`LoopDriver::Lent`, #948), so it may collect, beneath
/// the stub frame suspended at the pc past its load instruction, whose map
/// keeps its every register, and the frames beneath it at their calls'
/// return pcs. The driver goes back to `lent` however the loop ends.
pub(super) fn execute_lent(
    state: &mut VmState,
    unit: LoadedUnit,
    return_reg: Reg,
    lent: &mut LentDriver,
) -> Result<TaggedValue, VmError> {
    let depth_before = state.execution.depth();
    push_top_frame(state, unit, return_reg)?;
    #[expect(
        clippy::disallowed_methods,
        reason = "[may-collect][stub-lent][machine] the state is in the machine: the frame it \
                  pushed is the run's root, and this frame holds nothing. Its loop runs with the \
                  driver the load stub's `LoadLibraryAtCall` lent (Q3 on #782, #948), and may \
                  collect"
    )]
    let result = run_loop_until(state, depth_before, LoopDriver::Lent(lent));
    result
}

/// The main dispatch loop. Runs until `state.execution.depth() == exit_depth`.
///
/// Use `exit_depth = Depth::BASE` to run until the frame stack is fully empty
/// (top-level). Use the depth a nested thunk is called at to run it until it
/// returns there.
///
/// This is the only place that decides whether a transfer of control, a
/// continuation's arrival or an abort's landing, is this loop's business. It is
/// unless it left the re-entry boundary this loop runs in
/// (`VmState::reentry_kept`), and then the loop ends with the value parked and
/// [`VmError::ContinuationEscape`], as every synchronous boundary below reports
/// one, for a loop further out to take.
///
/// `driver` says whether the loop may collect (#702, #948):
/// [`LoopDriver::Entry`], the carrier's driver, which only a driver entry has
/// (`execute`); [`LoopDriver::Lent`], the driver a load stub's
/// `LoadLibraryAtCall` lent to the load it started ([`execute_lent`]); or
/// [`LoopDriver::Nested`], for every other entry, whose loop never collects.
pub(super) fn run_loop_until(
    state: &mut VmState,
    exit_depth: Depth,
    driver: LoopDriver<'_>,
) -> Result<TaggedValue, VmError> {
    let (installed, lent, guard) = match driver {
        LoopDriver::Entry(driver) => (Some(driver), None, None),
        LoopDriver::Lent(lent) => (Some(lent.take()), Some(lent), None),
        // A nested entry's caller has live values in Rust locals —
        // capture-time register clones, `mem::take`n buffers, primitive
        // argument vectors — that no root provider can see. So its loop runs
        // under a `NoGcScope`, with the driver of the loop it runs in hidden
        // for its extent. See `docs/GC_DESIGN.md` §7.
        //
        // This frame holds one such value itself: the descriptor of the code
        // the outer loop runs, saved below. So the scope is a holder's
        // guard, whose drop panics in a check build if a collection ran
        // inside it.
        LoopDriver::Nested => (None, None, Some(GcDeferGuard::holding(&state.heap))),
    };
    // The driver, for the polls to take (`VmState::driver`); the outer
    // loop's goes back when this one ends, a lent one to its lender, and a
    // driver entry's own to the carrier.
    let outer = std::mem::replace(&mut state.driver, installed);
    // The running code of the loop this one runs in (#836), put back however
    // this one ends, so that the outer loop's next poll still roots the
    // code its instruction is in; a loop writes its own where it gives the
    // machine back.
    //
    // Held in a Rust local across the nested loop, no root (#942). Beneath
    // a nested loop's guard nothing collects. Beneath a lent loop, which may
    // collect, it is the load stub's descriptor, the code of the frame whose
    // load instruction lent the driver, which `VmState::resume_codes` roots
    // for the machine's life (asserted in a check build, here and at the
    // lend): no collection frees it (decision D3 on #782, #948).
    //
    // A loop with the carrier's driver is outermost: no loop runs around
    // it, so it puts back no running code but `#f`, and saves nothing across
    // its run, which may collect.
    let running = (guard.is_some() || lent.is_some()).then(|| state.execution.running());
    if GC_CHECK && lent.is_some() {
        assert_eq!(
            running,
            lent::load_stub_desc(state),
            "a lent loop runs above the load stub's instruction (#948)"
        );
    }
    let exit = dispatch_loop(state, exit_depth);
    state
        .execution
        .set_running(running.unwrap_or(TaggedValue::FALSE));
    let ours = std::mem::replace(&mut state.driver, outer);
    match (lent, ours) {
        // Never dropped: a dropped driver goes back to the carrier, which
        // would let the next entry take it while the lender's loop runs.
        (Some(lent), Some(driver)) => lent.give_back(driver),
        (Some(_), None) => unreachable!("a lent loop ends with its driver"),
        (None, ours) => drop(ours),
    }
    drop(guard);
    exit
}

/// A re-entry boundary the machine is inside (`VmState::reentry`).
#[derive(Clone, Copy, Debug)]
pub(super) struct Boundary {
    /// Its name, never reused, so that it names one for the life of the machine.
    pub(super) id: u64,
    /// The stack's depth where it was entered, before the call it is for pushed
    /// anything.
    pub(super) outside: Depth,
}

/// Whether a dispatch loop may collect, and with whose driver
/// ([`run_loop_until`]).
pub(super) enum LoopDriver<'l> {
    /// The carrier's driver, which the driver entry (`execute`) took: the
    /// outermost loop.
    Entry(GcDriver),
    /// The driver a load stub's `LoadLibraryAtCall` lent to the load it
    /// started, for one of the load's body loops ([`execute_lent`], #948).
    Lent(&'l mut LentDriver),
    /// No driver: a nested entry, which runs under a `NoGcScope` and never
    /// collects.
    Nested,
}

/// [`run_loop_until`]'s loop, run with `VmState::driver` set for it.
fn dispatch_loop(state: &mut VmState, exit_depth: Depth) -> Result<TaggedValue, VmError> {
    // A nested loop that returns at its own exit depth pops no prompt there by
    // design (`pop_resolved_prompts`), so one opened *inside* it — by a
    // parameter converter, by a primitive's comparator — outlives the loop and is
    // found by the next abort. The loop closes its own on the way out, by this
    // count. A handler needs none: the frame that put it in effect is above the
    // exit depth, and has taken it off.
    //
    // Not the fix for a prompt a *continuation's snapshot* carries past its
    // own body: that one is closed on arrival (issue #176), because no loop
    // need return between the re-entry and the abort that finds it.
    let prompts_at_entry = state.execution.prompts().len();
    #[cfg(debug_assertions)]
    let handlers_at_entry = state.execution.handlers().len(&state.heap.borrow());
    // The re-entry boundaries this loop runs inside. A transfer that leaves the
    // innermost of them leaves this loop too, whatever frames it put on the
    // stack (`VmState::reentry_kept`).
    let boundaries = state.reentry.len();

    // A transfer can have landed in this boundary before its loop started, out
    // of a primitive that was called there first (`control::run_apply_proc`).
    if let Some(value) = state.pending_escape.take()
        && let Some(value) = take_transfer(state, value, exit_depth)
    {
        state.execution.close_prompts(prompts_at_entry);
        return Ok(value);
    }

    // The driver's entry: a poll site (§12, #700). A top-level form's run
    // starts here, with its frame complete at pc 0, and a collection posted
    // where none could run (a nested loop's, the previous form's last
    // stretch of returns) runs before the form's first instruction, however
    // few calls the form makes. An interrupt posted since is raised here,
    // as at any poll (#701).
    if let Err(e) = poll(state) {
        route_error(state, e)?;
    }

    loop {
        // No poll here (#700): the machine polls where `PRD/GC_PRD.md` §12
        // puts the poll sites, not before every instruction:
        // - at a closure's entry (`Running::entry_polls`, and the call paths
        //   in `control.rs`);
        // - on a generic call's return (`run_bytecode`);
        // - where an escape lands (below);
        // - at the loop's start (above).
        // A return is none, but runs a collection that has waited past the
        // bound (`collect_if_overdue`, #1205).
        // Every loop the compiler emits passes one, since its jumps only go
        // forward.
        let step = match state.tracer.clone() {
            #[cfg(feature = "jit")]
            None if state.jit.is_some() => run_bytecode::<false, true>(state, exit_depth),
            None => run_bytecode::<false, false>(state, exit_depth),
            Some(tracer) => {
                trace_before(state, &tracer);
                let step = run_bytecode::<true, false>(state, exit_depth);
                if let Ok(None) = step {
                    trace_after(state, &tracer);
                }
                step
            }
        };
        match step {
            Ok(Some(val)) => {
                // Fewer, where what the loop runs installed one before it, as a
                // callback that is `with-exception-handler` itself does
                // (`control::above_callback_frame` asks for all of them).
                #[cfg(debug_assertions)]
                assert!(
                    state.execution.handlers().len(&state.heap.borrow()) <= handlers_at_entry,
                    "a frame that returned left its handler in effect"
                );
                state.execution.close_prompts(prompts_at_entry);
                return Ok(val);
            }
            Ok(None) => continue,
            Err(e) => {
                // Checked before the catchability test on purpose: the
                // sentinel crosses the registry boundary as an ordinary
                // `VmError` and would otherwise look catchable and be handed
                // to a `guard`. See `VmState::pending_escape`.
                if let Some(value) = state.pending_escape.take() {
                    if state.reentry_kept.is_some_and(|kept| kept < boundaries) {
                        // Still in flight: this loop does not own the frame
                        // the escape landed in, so the one that does must
                        // still find it parked.
                        state.pending_escape = Some(value);
                        return Err(VmError::ContinuationEscape);
                    }
                    if let Some(value) = take_transfer(state, value, exit_depth) {
                        state.execution.close_prompts(prompts_at_entry);
                        return Ok(value);
                    }
                    // A continuation reinstated: a poll site (§12), since the
                    // frame it landed in resumes at a pc no entry poll sees.
                    if let Err(e) = poll(state) {
                        route_error(state, e)?;
                    }
                    continue;
                }

                route_error(state, e)?;
            }
        }
    }
}

/// Take a transfer that landed in the re-entry boundary of the loop that calls
/// this: every boundary further in has unwound, or this loop could not be
/// running. `Some` with `value`, the one it carries, where the stack is at the
/// loop's exit: what the loop runs has returned, through a continuation it
/// captured in tail position. Otherwise the frame it landed in is about to run.
fn take_transfer(
    state: &mut VmState,
    value: TaggedValue,
    exit_depth: Depth,
) -> Option<TaggedValue> {
    state.reentry_kept = None;
    let depth = state.execution.depth();
    debug_assert!(
        depth >= exit_depth,
        "a transfer kept a boundary it is outside of"
    );
    (depth == exit_depth).then_some(value)
}

/// Route `e`, an error a dispatch loop met, to the program's handlers:
/// raised non-continuably in the innermost, after which the loop goes on
/// with the handler's call, or answered when it is not catchable or no
/// handler is installed, for the loop to return.
pub(super) fn route_error(state: &mut VmState, e: VmError) -> Result<(), VmError> {
    clear_failed_destination(state);

    // Route catchable errors through exception handlers
    if is_catchable(&e) && state.has_handler() {
        let (kind, message) = classify_error(&e);
        let heap = state.heap.borrow();
        let irritants = super::control::exception_irritants(&heap, &e);
        let exception = heap.alloc_exception(kind, message, irritants);
        drop(heap);
        // The raise pushes `raise_step_stub` and the loop drives
        // it. Register 0 as the destination is a placeholder: this
        // error has no result slot, and a non-continuable raise
        // has no value to deliver — `ResumeRaise` raises the
        // secondary rather than reaching the stub's `Return`.
        //
        // It used to be delivered: the old path let a returning
        // handler write its value here, which is how `(list
        // (car 5))` under a returning handler answered `(())`
        // with the handler's value in r0 (Track L §6). That is
        // closed. What is left is narrower than what it replaced
        // — the `Return` is reachable only if the *secondary's*
        // own handler returns a value here — and an attempt to
        // build that (a composable continuation as the secondary's
        // handler) raises a tertiary instead and terminates at the
        // enclosing `guard`. Give the stub a sentinel destination
        // if a program is ever found that reaches it.
        return vm_raise_value(state, exception, 0, false);
    }
    Err(attach_source_location(state, e))
}

/// The harmless value in the destination of the instruction the top frame is
/// just past, which raised (`ExecutionState::await_destination`): the frame
/// waits there while a handler runs, and nothing will be delivered to it. A
/// call has done this already unless it failed before its callee ran, and a
/// frame at its entry is past no instruction.
#[cold]
fn clear_failed_destination(state: &mut VmState) {
    let Some(frame) = state.execution.top_frame() else {
        return;
    };
    let (pc, base) = (frame.pc, frame.register_base);
    // The top frame's code, which its frame roots.
    let Ok(code) = state.code_ref(frame.desc) else {
        return;
    };
    let failed = pc.checked_sub(1).and_then(|pc| code.instructions.get(pc));
    if let Some(dst) = failed.and_then(destination) {
        state.execution.await_destination(base, dst);
    }
}

/// The panic of a read of register `reg`, retired, at `pc` of `code`
/// (`VmState::read_of_a_retired_register`).
#[cold]
#[inline(never)]
fn retired_register(how: &str, reg: Reg, pc: usize, code: impl std::fmt::Display) -> ! {
    panic!(
        "read of a retired register {how}: r{reg} at pc {pc} of #{code} \
         (a liveness map said it was dead, or its activation never wrote \
         it; #625, #714, docs/GC_DESIGN.md §11)"
    )
}

/// GC safe point: the VM's root set, handed to the shared driver. Returns
/// whether a collection ran.
///
/// The protocol — `(gc)` honored in every mode, only the driver collects and
/// only at depth 0, one borrow spans the collection — lives in
/// `GcController::safe_point`; this supplies only what is VM-specific: the
/// machine's state, whose trace clears each frame's dead registers as it
/// reports the live ones (#906, `gc_roots::trace_frames`), so only in a
/// collection that runs (#702). It asks the depth first as well, which
/// answers a poll made beneath a `NoGcScope` without the call.
#[inline]
fn maybe_collect(state: &mut VmState, driver: &mut GcDriver) -> bool {
    if !state.mutator.poll_due() || state.mutator.no_gc_depth() != 0 {
        return false;
    }
    // The machine's own state, lent to the collection; the library registry
    // is registered with the heap, which waits while a load holds it (#682).
    GcController::safe_point(&state.gc, driver, |collect| collect(&[state]))
}

/// A poll site (`PRD/GC_PRD.md` §12, #700):
/// - a closure's entry, once the call paths have completed the callee's
///   frame, still at its pc 0;
/// - a generic call's return, where a continuation was reinstated, or a
///   parameter or a control primitive answered;
/// - a shadowed primitive's deoptimized call (`exec_call_primitive`);
/// - a loop's escape landing, and its start.
///
/// A load of the poll word, and the rest only when something is posted: then
/// a posted interrupt is raised, and a posted collection runs if the running
/// loop holds the driver at depth 0, with every frame at the pc it resumes
/// from.
///
/// An interrupt comes back as [`VmError::Interrupt`], which the loop routes
/// like any error the instruction met: raised non-continuably in the
/// innermost handler, or returned when there is none (#701).
///
/// First, in a check build, it asserts that no `AssertNoGc` window is open,
/// whether or not anything is posted (#864): a window opened and closed
/// inside one instruction, with a poll between, is one the dispatch loop's
/// check on each iteration never sees. Nothing in a plain release build.
#[inline]
pub(super) fn poll(state: &mut VmState) -> Result<(), VmError> {
    state.assert_no_gc.assert_none_open();
    // Stress's count, in a check build (5e.4, #1057): `poll_slow` keeps it
    // in a plain one.
    if state.mutator.count_poll() {
        GcController::post_counted(&state.heap);
    }
    // The frame-entry check and the poll, in one compare (§12, #907): the
    // poll word is zero while something is posted, and the address of the
    // stack's limit otherwise, so the stack's top is at or past it in
    // either case.
    if state.execution.top_address() >= state.mutator.limit() {
        return poll_slow(state);
    }
    Ok(())
}

/// Service what is posted: an interrupt wherever the poll is, beneath a
/// `NoGcScope` too (#701); a collection only where the running loop holds
/// the driver (`VmState::driver`): the outermost loop, or a load stub's lent
/// load's (#948); every other nested loop has none, and collects nothing
/// (#702). A post it could not service waits for the next safe point that
/// may collect.
#[cold]
#[inline(never)]
fn poll_slow(state: &mut VmState) -> Result<(), VmError> {
    if state.mutator.count_held_poll() {
        GcController::post_counted(&state.heap);
    }
    if state.mutator.take_signal() {
        return Err(VmError::Interrupt);
    }
    if !collect_or_raise(state)? {
        sweep_posted(state);
    }
    // The stack (#907). Asked of the carrier's limit, not of the poll word,
    // which still reads zero where a post could not be serviced here (a
    // collection posted beneath a nested loop with no driver).
    if state.execution.top_address() >= state.mutator.stack_limit() {
        return Err(state.stack_exhausted());
    }
    Ok(())
}

/// Run the posted collection, where the running loop holds the driver.
/// Answers whether it ran.
fn collect_posted(state: &mut VmState) -> bool {
    let Some(mut driver) = state.driver.take() else {
        return false;
    };
    let collected = maybe_collect(state, &mut driver);
    state.driver = Some(driver);
    if collected {
        state.after_collection();
    }
    collected
}

/// Run a slice of the last collection's sweep, if it has one left (5e.5,
/// #1057).
fn sweep_posted(state: &VmState) {
    if state.mutator.sweep_posted() {
        GcController::sweep_slice(&state.heap);
    }
}

/// What a return does while something is posted (#1205): it runs a
/// collection that has waited past the bound (`Heap::collection_overdue`),
/// and raises `&heap-exhausted` if that found the heap full (5e.9, #1057),
/// or it runs a slice of the last one's sweep, so that a long ascent does not come
/// here at each return for it, and leaves everything else for the next
/// poll. A return is otherwise no poll site (`docs/GC_DESIGN.md` §7), so
/// that a deep recursion's ascent is not collected at each threshold with
/// the stack still deep; without the bound the ascent's allocation, however
/// much, waited for its end.
#[cold]
#[inline(never)]
fn collect_if_overdue(state: &mut VmState) -> Result<(), VmError> {
    sweep_posted(state);
    if state.driver.is_none() || state.mutator.no_gc_depth() != 0 {
        return Ok(());
    }
    if switches::collect_at_returns() {
        state.heap.borrow().request_gc();
    } else if !state.heap.borrow().collection_overdue() {
        return Ok(());
    }
    collect_or_raise(state)?;
    Ok(())
}

/// [`collect_posted`], for a safe point that may raise: whether it collected,
/// or `&heap-exhausted` where that found too much live for the heap's limit
/// (5e.9, #1057).
fn collect_or_raise(state: &mut VmState) -> Result<bool, VmError> {
    let collected = collect_posted(state);
    if collected && state.heap.borrow().exhausted().is_some() {
        return Err(state.heap_exhausted());
    }
    Ok(collected)
}

/// Point B (#677): where a library's load ends at the top level, a pending
/// collection runs here rather than waiting for the next form that runs
/// code, which a run of `define-library` forms never reaches (#614). The
/// same safe point a dispatch loop polls, outside any loop: it takes the
/// carrier's driver, so it collects only where no driver entry is running
/// and no `NoGcScope` is open (#702), and does nothing anywhere else.
///
/// It is a poll, and stress counts it as one.
pub(crate) fn collect_if_pending(state: &mut VmState) {
    GcController::count_poll_outside(&state.heap);
    if !state.mutator.gc_posted() || state.mutator.no_gc_depth() != 0 {
        return;
    }
    let Some(mut driver) = GcDriver::acquire(&state.heap) else {
        return;
    };
    AssertNoGcCount::of(&state.heap).assert_none_open();
    if maybe_collect(state, &mut driver) {
        state.after_collection();
    }
}

/// The safe point before a loader takes up a form of a library's body, whose
/// expansion no collection interrupts: a collection posted, or one the
/// heap's limit asks for ahead of it (`Heap::make_room_ahead`; 5g.6, #1059),
/// runs here. With the driver the load was `lent`, and otherwise where
/// [`collect_if_pending`] collects. The form is still the registry entry's,
/// which roots it, as it does the forms after it while this one runs.
pub(crate) fn collect_ahead_of_form(state: &mut VmState, lent: Option<&mut LentDriver>) {
    state.heap.borrow().make_room_ahead(Stretch::Form);
    let Some(lent) = lent else {
        return collect_if_pending(state);
    };
    GcController::count_poll_outside(&state.heap);
    AssertNoGcCount::of(&state.heap).assert_none_open();
    if maybe_collect(state, lent.driver_mut()) {
        state.after_collection();
    }
}

/// The collection a library read that ran out of file descriptors asks for,
/// before the loader parses again (#783): run where the load may collect,
/// with the carrier's driver, outside any run, and with no `NoGcScope` open,
/// as point B's [`collect_if_pending`] does, but whether or not one is
/// pending and in every mode, as an open's is (`GcController::collect_at_call`).
/// With no driver to take, or beneath a `NoGcScope`, it is posted and counted
/// (`deferred-collections`). Returns whether a collection ran.
pub(crate) fn collect_for_loader(state: &mut VmState) -> bool {
    let Some(mut driver) = GcDriver::acquire(&state.heap) else {
        GcController::post_at_call(&state.heap, AtCall::Asked(CollectKind::Major));
        return false;
    };
    let at = AtCall::Asked(CollectKind::Major);
    let collected =
        GcController::collect_at_call(&state.gc, &mut driver, at, |collect| collect(&[&*state]));
    if collected {
        state.after_collection();
    }
    collected
}

/// The idle collection of a wait that begins outside any run, the REPL's at
/// its prompt (5e.6, #1057): run if one is due (`heap/idle.rs`), with the
/// carrier's driver. A run in progress holds the driver, and nothing
/// collects or is posted then. Returns whether a collection ran.
pub(crate) fn collect_idle(state: &mut VmState) -> bool {
    let Some(mut driver) = GcDriver::acquire(&state.heap) else {
        return false;
    };
    let collected =
        GcController::collect_at_call(&state.gc, &mut driver, AtCall::Idle, |collect| {
            collect(&[&*state])
        });
    if collected {
        state.after_collection();
    }
    collected
}

/// A collection a resumable primitive asked for at its call (`Step::Collect`,
/// #639), run by `CollectAtCall` in `resume_stub`'s frame with the caller
/// suspended beneath it: the VM's root set, handed with the running loop's
/// driver to `GcController::collect_at_call`, which collects at depth 0 and
/// otherwise posts the collection and counts it. A nested loop with no
/// driver posts it (`GcController::post_at_call`, #702). Returns whether a
/// collection ran.
///
/// The poll is inside an instruction, where nothing is held in Rust: the
/// stub frame has just been entered, so every value the call needs is in its
/// registers or the caller's, and the running code (the stub's) is in the
/// code store. Dead registers are cleared by the collection's own trace, as at
/// `maybe_collect`'s (#906), and so only where the collection runs, with
/// the driver at depth 0. A nested loop with no driver never gets that far.
/// A load stub's lent load does (#948): a `(gc)` in a library's body that a
/// running program's `environment` loads collects here, with the load
/// stub's frame beneath the lent loop, suspended in the middle of its
/// `LoadLibraryAtCall` at a pc whose map keeps every register, and every
/// frame beneath that at a call's return pc, so the walk clears only what
/// no frame reads again.
///
/// Or the idle collection of a read that is about to wait (5e.6, #1057),
/// which is not posted where it cannot run.
fn collect_at_call(state: &mut VmState, at: AtCall) -> bool {
    let Some(mut driver) = state.driver.take() else {
        GcController::post_at_call(&state.heap, at);
        return false;
    };
    // As at a safe point: the registered registry makes the collection wait
    // while a load holds it, which posts it (#682).
    let collected =
        GcController::collect_at_call(&state.gc, &mut driver, at, |collect| collect(&[&*state]));
    state.driver = Some(driver);
    if collected {
        state.after_collection();
    }
    collected
}

/// Attach a source location to an error that nothing handled, if it doesn't
/// already have one: the innermost place in the program that the machine is at,
/// from the source map of each frame's code and the frame's pc.
///
/// Three kinds of frame are passed over, for the call that made them:
///
/// - A stub the runtime builds rather than compiles, whose source map is empty.
///   It can be the top frame when an error is raised, since a thunk that a stub
///   called tail-calls out of its own frame.
/// - Code of the libraries Patina comes with ([`bundled_libraries`]), such as
///   `map` calling the program's procedure or `parameterize` a converter. The
///   program's call is the reader's; a line of `higher_order.scm` is not (#806).
///   Where no frame is the program's, as in a bundled library's own body, the
///   innermost of these is answered after all.
/// - Nothing else. A frame of the program's with no location at its pc ends the
///   search, rather than blame its caller (#792).
///
/// Walks no further than it must, but that is every frame of a deep recursion
/// inside a library. So [`route_error`] calls it once a form, for the error that
/// ends it, and not for one a handler takes, whose location nothing reads.
#[cold]
fn attach_source_location(state: &VmState, e: VmError) -> VmError {
    // Don't double-wrap if already has a location.
    if e.source_location().is_some() {
        return e;
    }
    let bundled = bundled_libraries(state);
    let in_bundled = |at: &SourceLocation| {
        (bundled.as_ref()).is_some_and(|dir| Path::new(&*at.source).starts_with(dir))
    };
    let mut in_library = None;
    let mut passed = None;
    for frame in state.execution.frames() {
        // A recursion's frames are at one call.
        let here = Some((frame.desc, frame.pc));
        if here == passed {
            continue;
        }
        let Some(code) = CodeRef::of(&state.heap.borrow(), frame.desc) else {
            continue;
        };
        // PC was already advanced before dispatch, so use pc-1.
        match code.source_location(frame.pc.saturating_sub(1)) {
            Some(at) if in_bundled(at) => {
                in_library.get_or_insert_with(|| at.clone());
            }
            Some(at) => return e.at(at.clone()),
            None => {
                // A stub's map is empty, and a library's names its file.
                let mut places = code.source_map.iter().filter_map(|(_, at)| at.as_ref());
                if !code.source_map.is_empty() && !places.next().is_some_and(in_bundled) {
                    break;
                }
            }
        }
        passed = here;
    }
    e.at_opt(in_library)
}

/// The directory of the libraries Patina comes with, told by where this
/// machine's `(scheme base)` was loaded from. `None` until it has been.
fn bundled_libraries(state: &VmState) -> Option<PathBuf> {
    let registry = state.library_registry.as_ref()?.try_borrow().ok()?;
    let base = registry.get(&["scheme".to_string(), "base".to_string()])?;
    let dir = base.source.as_deref()?.parent()?.parent()?;
    Some(dir.to_path_buf())
}

/// `LoadGlobal`'s read of operand `k` where the linked read found `UNBOUND`
/// (#836): a placeholder, a host namespace's read-through record, or the
/// by-name record, which [`LinkTable::read_cold`] reads as
/// `Environment::get` reads the name; a pinned entry's of a name its library
/// does not bind, which is unbound (#1598); a name that is a keyword now,
/// which is an error that says so (#1624); and a shadowed primitive's
/// deoptimization's, for the same entries. Out of line, so the linked read
/// stays two loads and a test in the dispatch loop, and the one frame of a
/// cold read: `read_cold` is inlined here.
#[cold]
#[inline(never)]
pub(super) fn load_global_cold(
    state: &VmState,
    links: &LinkTable,
    k: LinkIdx,
) -> Result<TaggedValue, VmError> {
    let name = links.name(k);
    let found = links.read_cold(&state.heap, k);
    match found.and_then(|bound| state.heap.borrow().syntax_as_a_value(name, bound)) {
        Some(message) => Err(VmError::Runtime { message }),
        None => found.ok_or_else(|| VmError::UnboundVariable { name: name.clone() }),
    }
}

/// `StoreGlobal`'s store to operand `k` where the table resolves no cell
/// (`LinkTable::assignee`, #836): a placeholder, the by-name record, a host
/// namespace's read-through record over a parent's placeholder or under a
/// visible scoped definition of the host's own. By name in the table's
/// namespace, as `set` finds it; marking first by the binding `get` finds,
/// which may be a parent's or a visible scoped definition. An unbound name
/// is an error, as it was. (A template's assignment to a binding private
/// to its library is linked, #837, and no longer comes here by a
/// macro-expansion alias.)
///
/// A pinned operand (#837), one the desugarer linked, is never stored by
/// name: its spelling in the namespace may be another binding than the one
/// it links, and writing that would be #438's capture. Its record's cell
/// holds `UNBOUND` to be here, as that of a name does which a library's macro
/// wrote and the library does not bind (#1598), or a keyword's (#1624), and
/// the store is refused.
#[cold]
#[inline(never)]
fn store_global_cold(
    state: &mut VmState,
    links: &LinkTable,
    k: LinkIdx,
    val: TaggedValue,
) -> Result<(), VmError> {
    let name = links.name(k);
    if !links.is_pinned(k) {
        let ns = links.namespace().expect("a unit's table is linked at load");
        let view = NamespaceView::of(ns);
        mark_if_shadowing_primitive(state, view, name, val);
        if view.set(&state.heap, name, val).is_ok() {
            return Ok(());
        }
    }
    // Refused, and for what reading the name is refused for: it is unbound, or
    // a keyword, which an assignment makes no variable of (#1624).
    load_global_cold(state, links, k)?;
    Err(VmError::UnboundVariable { name: name.clone() })
}

/// Run bytecode until an instruction needs the machine whole, and then that
/// instruction: what it came to, `Some` where it ended the loop. The one
/// place where instructions are decoded and run (D3 of `PRD/JIT_PRD.md`).
///
/// `run` is the machine while the instructions run, with the program counter,
/// the registers' address and the running code in this function's locals
/// ([`running`]). An arm does the common case of its instruction with it, and
/// falls out of the `match` to the next. The rest of an arm, and the whole of
/// a rare one, is a closure handed to [`Running::outside`], which gives the
/// machine back first: what is in it reads and writes `state`, the registers
/// by `state.reg_at(base, …)` and `ExecutionState::set_top`, and answers what
/// the instruction came to. `dispatch_loop` then comes back here.
///
/// With `TRACED`, for an attached tracer, one instruction and no more. With
/// `TIER`, code that is entered often is compiled and run so (#1441): a loop of
/// its own, so that the other pays nothing for it.
#[inline(never)]
fn run_bytecode<const TRACED: bool, const TIER: bool>(
    state: &mut VmState,
    exit_depth: Depth,
) -> Step {
    let mut run = Running::enter(state, exit_depth);
    // Of its own, so that no closure in an arm borrows `run` for it, and with
    // it the rest of `run`, which then stays in memory.
    let heap = run.heap();

    /// Register `$reg` of the running frame.
    macro_rules! get {
        ($reg:expr) => {
            // SAFETY: an operand of the running instruction, as every use
            // below passes.
            unsafe { run.get($reg) }
        };
    }
    /// Write register `$reg` of the running frame.
    macro_rules! set {
        ($reg:expr, $value:expr) => {{
            let value = $value;
            // SAFETY: as `get!`'s.
            unsafe { run.set($reg, value) }
        }};
    }
    /// Go on at `$target`.
    macro_rules! jump {
        ($target:expr) => {
            // SAFETY: the running instruction's target, as every use below
            // passes.
            unsafe { run.jump($target) }
        };
    }
    /// Call the primitive `$id`, which the program has not rebound, on
    /// `$args`: here if it takes the context, and otherwise by `$slow`.
    macro_rules! primitive {
        ($id:expr, $args:expr, $dst:ident, $slow:expr) => {
            match run.call_primitive($id, $args) {
                Ok(Some(value)) => set!($dst, value),
                Ok(None) => return run.outside($slow),
                Err(error) => {
                    return run
                        .outside(move |state, base| cx_call_failed(state, base, $dst, error));
                }
            }
        };
    }
    /// Call the primitive `$id` on the registers `$args` by the site's
    /// `$entry`; and by `$slow` where it has none, or where the program has
    /// rebound the primitive or a host replaced it since the code was loaded.
    macro_rules! enter_primitive {
        ($id:ident, $entry:ident, $args:ident, $dst:ident, $slow:expr) => {{
            let PrimitiveEntry(Some(handler)) = $entry else {
                return run.outside($slow);
            };
            if !run.enters($id) {
                return run.outside($slow);
            }
            let mut buffer = [const { MaybeUninit::uninit() }; INLINE_ARGS];
            // SAFETY: the instruction's operands.
            let staged = unsafe { run.stage($args, &mut buffer) };
            match run.call_handler(handler, staged) {
                Ok(value) => set!($dst, value),
                Err(error) => {
                    return run
                        .outside(move |state, base| cx_call_failed(state, base, $dst, error));
                }
            }
        }};
    }
    /// The answer of `$test` of register `$a` and of what `$b` is: `$then`
    /// with it as `$holds`. Where it cannot be told here, the registry's
    /// handler writes `$dst`, and where the program has rebound the
    /// predicate, its call does.
    macro_rules! test {
        ($test:ident, $a:ident, $b:ident, $dst:ident, $id:ident, $link:ident, |$holds:ident| $then:expr) => {{
            let x = get!($a);
            let unshadowed = run.unshadowed($id);
            // Register `b` is read only by a test of two: it may be dead.
            let answer = match $test {
                _ if !unshadowed => None,
                TestOp::Not => Some(!x.is_truthy()),
                TestOp::NullP => Some(x.is_null()),
                TestOp::PairP => Some(x.is_pair()),
                TestOp::VectorP => Some(x.is_vector()),
                TestOp::SymbolP => Some(heap.is_symbol(x)),
                // The words compared, with no heap read (4g.7, #1025).
                TestOp::Eq => Some(x.raw() == get!($b).raw()),
                TestOp::ZeroP => number_eq(heap, x, TaggedValue::fixnum(0)),
                TestOp::Lt => number_lt(heap, x, get!($b)),
                TestOp::Gt => number_lt(heap, get!($b), x),
                TestOp::Le => number_le(heap, x, get!($b)),
                TestOp::Ge => number_le(heap, get!($b), x),
                TestOp::NumEq => number_eq(heap, x, get!($b)),
                TestOp::LtLiteral => number_lt(heap, x, literal_operand($b)),
                TestOp::GtLiteral => number_lt(heap, literal_operand($b), x),
                TestOp::LeLiteral => number_le(heap, x, literal_operand($b)),
                TestOp::GeLiteral => number_le(heap, literal_operand($b), x),
                TestOp::NumEqLiteral => number_eq(heap, x, literal_operand($b)),
            };
            match answer {
                Some($holds) => $then,
                None => {
                    let (y, count) = match $test.right() {
                        Right::Nothing => (x, 1),
                        Right::Register => (get!($b), 2),
                        Right::Literal => (literal_operand($b), 2),
                    };
                    let operands = [x, y];
                    let slow = move |state: &mut VmState, base| {
                        let args = &operands[..count];
                        exec_call_primitive(state, base, $id, $link, args, $dst, exit_depth)
                    };
                    if !unshadowed {
                        return run.outside(slow);
                    }
                    primitive!($id, &operands[..count], $dst, slow);
                }
            }
        }};
    }
    /// An inline primitive opcode (Track P P3): `$fast`, an `Option`, while
    /// the program has not rebound the primitive; then the registry's
    /// handler, by the way every other primitive call takes, so that results,
    /// promotion and error messages are its; and a rebound one's call.
    macro_rules! inline_primitive {
        ($id:ident, $link:ident, $dst:ident, [$($arg:expr),+], $fast:expr) => {{
            let unshadowed = run.unshadowed($id);
            match if unshadowed { $fast } else { None } {
                Some(value) => set!($dst, value),
                None => {
                    let args = [$($arg),+];
                    let slow = move |state: &mut VmState, base| {
                        exec_call_primitive(state, base, $id, $link, &args, $dst, exit_depth)
                    };
                    if !unshadowed {
                        return run.outside(slow);
                    }
                    primitive!($id, &args, $dst, slow);
                }
            }
        }};
    }
    /// The top frame is at its code's start, and the poll is done: run what of
    /// it is compiled.
    macro_rules! start {
        () => {
            #[cfg(feature = "jit")]
            if TIER && run.enter_compiled() {
                return run.outside(|state, _| outside_compiled(state));
            }
        };
    }
    /// The callee's frame is complete, and at its entry: the poll that every
    /// loop of the program passes (§12, #700).
    macro_rules! enter_callee {
        () => {
            if run.entry_polls() {
                return run.outside(|state, _| poll_slow(state).map(|()| None));
            }
            start!();
        };
    }

    // A frame that was pushed outside, or a callee whose poll was due.
    #[cfg(feature = "jit")]
    if run.at_start() {
        start!();
    }

    loop {
        match *run.fetch() {
            // ── Load / Store ────────────────────────────────────────────
            Instruction::LoadImmediate { dst, val } => set!(dst, val),

            Instruction::LoadConst { dst, idx } => {
                // SAFETY: the running instruction's operand.
                set!(dst, unsafe { run.constant(idx as usize) });
            }

            Instruction::Move { dst, src } => set!(dst, get!(src)),

            Instruction::LoadClosure { dst, slot } => {
                // SAFETY: the instruction's operand.
                match unsafe { run.free_variable(slot) } {
                    Some(value) => set!(dst, value),
                    None => return run.outside(move |_, _| Err(no_free_variable(slot))),
                }
            }

            Instruction::LoadSelf { dst } => match run.closure() {
                Some(closure) => set!(dst, closure),
                None => {
                    return run.outside(|_, _| {
                        Err(VmError::Runtime {
                            message: "LoadSelf in non-closure frame".into(),
                        })
                    });
                }
            },

            // link[k] → record → cell → value (#836): the unit's table,
            // linked where it was compiled, names the record, so the read
            // keys on the binding, never the spelling.
            Instruction::LoadGlobal { dst, link } => {
                let links = run.links();
                match links.get(heap, link) {
                    Some(value) => set!(dst, value),
                    None => {
                        return run.outside(move |state, base| {
                            let value = load_global_cold(state, links, link)?;
                            state.execution.set_top(base, dst, value);
                            Ok(None)
                        });
                    }
                }
            }

            // #852's order: the old value from the cell the store writes,
            // the mark, which only a primitive's needs, then the store.
            Instruction::StoreGlobal { link, src } => {
                let (value, links) = (get!(src), run.links());
                match links.assignee(heap, link) {
                    Some((cell, old)) if !heap.is_primitive(old) => {
                        LinkTable::assign(heap, cell, value);
                    }
                    _ => {
                        return run.outside(move |state, _| {
                            store_global(state, links, link, value)?;
                            Ok(None)
                        });
                    }
                }
            }

            // By name, in the namespace the unit was linked in:
            // `define_record` stores into the namespace's own cell, re-points
            // a record over an import, or adopts the placeholder or the
            // read-through record the unit's table links, keeping its word,
            // and reports the definition to `PATINA_SCOPE_TRACE` (#836).
            Instruction::Define { link, src } => {
                let (value, links) = (get!(src), run.links());
                return run.outside(move |state, _| {
                    let ns = links.namespace().expect("a unit's table is linked at load");
                    define_global(state, ns, Rc::clone(links.name(link)), value);
                    Ok(None)
                });
            }

            // ── Closures and variables' cells ───────────────────────────
            Instruction::MakeClosure {
                dst,
                code,
                ref free_vars,
            } => {
                // SAFETY: the running instruction's operands.
                set!(dst, unsafe {
                    run.make_closure(code.constant_index(), free_vars)
                });
            }

            Instruction::AllocCell { dst, src } => {
                set!(dst, heap.alloc_mutable_cell(get!(src)));
            }

            Instruction::ReadCell { dst, cell } => match heap.read_mutable_cell(get!(cell)) {
                Some(value) => set!(dst, value),
                None => return run.outside(|_, _| Err(not_a_cell("ReadCell"))),
            },

            Instruction::WriteCell { cell, src } => {
                let (cell, value) = (get!(cell), get!(src));
                // SAFETY: the instruction's operands, read from its
                // registers: live words of this heap, and nothing collects
                // while the store runs.
                let (cell, value) = unsafe {
                    (
                        patina_core::Value::from_tagged(cell),
                        patina_core::Value::from_tagged(value),
                    )
                };
                // Through the funnel (#708), which checks the holder.
                if !heap.try_store(patina_core::CellValue(cell), value) {
                    return run.outside(|_, _| Err(not_a_cell("WriteCell")));
                }
            }

            // ── Control Flow ────────────────────────────────────────────
            Instruction::Jump { target } => jump!(target),

            Instruction::JumpIf { cond, target } => {
                if get!(cond) != TaggedValue::FALSE {
                    jump!(target);
                }
            }

            Instruction::JumpUnless { cond, target } => {
                if get!(cond) == TaggedValue::FALSE {
                    jump!(target);
                }
            }

            Instruction::JumpUnlessShadowed { form, target } => {
                if run.control_unshadowed(form) {
                    jump!(target);
                }
            }

            // ── Function Calls ──────────────────────────────────────────
            Instruction::Call {
                func,
                ref args,
                dst,
            } => {
                let callee = get!(func);
                // SAFETY: the running instruction's operands.
                if !unsafe { run.call(callee, args, dst) } {
                    return run.outside(|state, base| {
                        let args = registers_at(state, base, args);
                        let code = CodeRef::of_closure(&state.heap.borrow(), callee);
                        state.execution.await_destination(base, dst);
                        call_value_with_probe(state, callee, code, &args, dst)?;
                        // A generic call's return: a poll site (§12). A
                        // closure's frame polled at its entry instead.
                        if code.is_none() {
                            poll(state)?;
                        }
                        Ok(None)
                    });
                }
                enter_callee!();
            }

            Instruction::TailCall { func, ref args } => {
                let callee = get!(func);
                // SAFETY: the running instruction's operands.
                if !unsafe { run.tail_call(callee, args) } {
                    return run.outside(|state, base| {
                        let args = registers_at(state, base, args);
                        let code = CodeRef::of_closure(&state.heap.borrow(), callee);
                        let exit =
                            tail_call_value_with_probe(state, callee, code, &args, exit_depth)?;
                        if exit.is_none() && code.is_none() {
                            poll(state)?;
                        }
                        Ok(exit)
                    });
                }
                enter_callee!();
            }

            // The same dispatcher `Call` uses, so `apply` accepts every
            // callee a direct call accepts: continuations and VM-intercepted
            // control primitives included.
            Instruction::Apply {
                func,
                ref args,
                dst,
            } => {
                return run.outside(|state, base| {
                    let callee = state.reg_at(base, func);
                    let args = spread_apply_args(state, base, args)?;
                    state.execution.await_destination(base, dst);
                    call_value(state, callee, &args, dst)?;
                    poll(state)?;
                    Ok(None)
                });
            }

            // Likewise the dispatcher `TailCall` uses.
            Instruction::TailApply { func, ref args } => {
                return run.outside(|state, base| {
                    let callee = state.reg_at(base, func);
                    let args = spread_apply_args(state, base, args)?;
                    let exit = tail_call_value(state, callee, &args, exit_depth)?;
                    if exit.is_none() {
                        poll(state)?;
                    }
                    Ok(exit)
                });
            }

            Instruction::Return { val } => {
                let result = get!(val);
                #[cfg(feature = "jit")]
                let address = if TIER { run.return_address() } else { 0 };
                if !run.return_value(result) {
                    return run.outside(move |state, _| {
                        let frame = state.execution.pop_frame();
                        let depth = state.execution.depth();
                        if depth == exit_depth || depth == Depth::BASE {
                            // Reached target depth (or absolute bottom): this
                            // loop is done. Handlers installed under it close
                            // in the loop itself.
                            return Ok(Some(result));
                        }
                        // Write result into caller's return_reg.
                        (state.execution).return_into(ReturnFrame::Top, frame.return_reg, result);
                        pop_resolved_prompts(state, exit_depth);
                        if state.mutator.poll_due() || switches::collect_at_returns() {
                            collect_if_overdue(state)?;
                        }
                        Ok(None)
                    });
                }
                // No poll site, but the bound of a posted collection's wait
                // (#1205): the frame is at the pc it resumes from, its result
                // written, as after a generic call that answered at once.
                if run.return_polls() {
                    return run.outside(|state, _| collect_if_overdue(state).map(|()| None));
                }
                #[cfg(feature = "jit")]
                if address != 0 && run.go_on_compiled(address, result) {
                    return run.outside(|state, _| outside_compiled(state));
                }
            }

            // ── call-with-values (instruction-level) ────────────────────
            Instruction::CallWithValues {
                dst,
                consumer,
                producer_result,
            } => {
                return run.outside(move |state, base| {
                    let consumer_val = state.reg_at(base, consumer);
                    let produced_vals = unpack_values(state, state.reg_at(base, producer_result));
                    state.execution.await_destination(base, dst);
                    if let Some(result) = call_any(state, consumer_val, &produced_vals, dst)? {
                        (state.execution).return_into(ReturnFrame::Top, dst, result);
                    }
                    poll(state)?;
                    Ok(None)
                });
            }

            // A tail call of the consumer like any other, so it goes where
            // `TailCall`'s callee does: a primitive consumer runs *before*
            // this frame is popped. Popping first, as this arm did until
            // #420, put the primitive at the very depth a continuation its
            // callback invokes restores to, which is how an escape was told
            // then — `(call/cc (lambda (k) (call-with-values … member)))`
            // with a comparator that called `k` lost the escape and answered
            // `member`'s own result. The continuation's re-entry boundaries
            // tell it now (`VmState::reentry`).
            Instruction::TailCallWithValues {
                consumer,
                producer_result,
            } => {
                return run.outside(move |state, base| {
                    let consumer_val = state.reg_at(base, consumer);
                    let produced_vals = unpack_values(state, state.reg_at(base, producer_result));
                    let exit = tail_call_value(state, consumer_val, &produced_vals, exit_depth)?;
                    if exit.is_none() {
                        poll(state)?;
                    }
                    Ok(exit)
                });
            }

            // ── dynamic-wind (instruction-level) ────────────────────────
            Instruction::PushWind { before, after } => {
                return run.outside(move |state, base| {
                    let before_val = state.reg_at(base, before);
                    let after_val = state.reg_at(base, after);
                    let (handlers, prompts) =
                        (state.execution.handlers(), state.execution.prompts().len());
                    let record = DynamicWindRecord::new(before_val, after_val, handlers, prompts);
                    state.execution.push_wind(record);
                    Ok(None)
                });
            }

            // Pop the top wind record. The after-thunk is called by a
            // separate Call instruction emitted after this in the codegen.
            Instruction::PopWind => {
                return run.outside(|state, _| {
                    if !state.execution.winds().is_empty() {
                        state.execution.pop_wind();
                    }
                    Ok(None)
                });
            }

            // A resumable primitive's call has returned into `resume_stub`'s
            // frame; see [`Instruction::ResumePrimitive`].
            Instruction::ResumePrimitive => {
                return run.outside(|state, base| {
                    super::control::resume_primitive(state, base).map(|()| None)
                });
            }

            // A resumable primitive asked for a collection at its call; see
            // [`Instruction::CollectAtCall`].
            Instruction::CollectAtCall { at } => {
                return run.outside(move |state, base| {
                    let collected = TaggedValue::boolean(collect_at_call(state, at));
                    (state.execution).set_top(base, resume_step::RESULT, collected);
                    Ok(None)
                });
            }

            // A built-in primitive asked for a library to be loaded at its
            // call; see [`Instruction::LoadLibraryAtCall`].
            Instruction::LoadLibraryAtCall => {
                return run.outside(|state, base| {
                    super::control::load_at_call(state, base).map(|()| None)
                });
            }

            // A promise's thunk has returned into `force_stub`'s frame; see
            // [`Instruction::ResumeForce`].
            Instruction::ResumeForce => {
                return run.outside(|state, base| {
                    super::control::resume_force(state, base).map(|()| None)
                });
            }

            // The thunk of a `with-exception-handler` has returned into its
            // stub frame; see [`Instruction::PopHandler`].
            Instruction::PopHandler => {
                return run.outside(|state, _| {
                    state.execution.pop_handler(&state.heap.borrow());
                    Ok(None)
                });
            }

            // A procedure that a primitive called has returned, and the
            // primitive has gone; see [`Instruction::RefuseReturn`].
            Instruction::RefuseReturn => {
                return run.outside(|state, base| {
                    super::control::refuse_return(state, base).map(|()| None)
                });
            }

            // The handler of a raise has returned. Its stub frame says which
            // raise this was and what that still owes; see
            // [`Instruction::ResumeRaise`].
            Instruction::ResumeRaise => {
                return run.outside(|state, base| resume_raise(state, base).map(|()| None));
            }

            // A `before` thunk of a composable invoke's extent re-entry has
            // returned. Its stub frame holds the rest of the invoke; take it
            // and go on.
            Instruction::ResumeComposableInvoke => {
                return run.outside(|state, base| {
                    resume_composable_invoke_step(state, base).map(|()| None)
                });
            }

            // A wind thunk of a jump has returned. Its stub frame holds the
            // rest of the jump; take it and go on travelling.
            Instruction::ResumeWindJump => {
                return run.outside(|state, base| {
                    let target = state.reg_at(base, wind_step::TARGET);
                    let value = state.reg_at(base, wind_step::VALUE);
                    let entering = state.reg_at(base, wind_step::ENTERING);
                    let window = AssertNoGc::new(state.heap());
                    // The stub frame stays on top for the whole travel
                    // (#714): the next step restarts it in place, and arrival
                    // replaces it with the target's frames. So `target`, the
                    // continuation object each step reads its words in
                    // (#945), stays rooted in its window, with `value`, and
                    // no word is left outside a frame's window. The frame was
                    // popped here until then, its window kept on the register
                    // file as the two's only root, a word outside every
                    // window that an interleaved stack cannot keep
                    // (`PRD/GC_PRD.md` §11.1, invariant 1).
                    //
                    // `window` asserts no safe point from here to the step's
                    // end, inside `step_wind_jump_with`, which closes it
                    // (#624): the step holds the target's head, its extents
                    // by value, and on arrival holds `value` in a Rust local
                    // from the restore to the delivery.
                    Err(resume_wind_jump(state, target, value, entering, window))
                });
            }

            // ── Continuations ───────────────────────────────────────────
            // Never goes on: the travel either pushed a thunk's frames or
            // landed, and either way the loop that owns what is on the stack
            // decides, as for every other continuation invoke. `dst` was the
            // hole of the capture an abort made until #1029; nothing is
            // captured now.
            Instruction::AbortToPrompt { tag, val, dst: _ } => {
                return run.outside(move |state, base| {
                    let tag_val = state.reg_at(base, tag);
                    let abort_val = state.reg_at(base, val);
                    let prompt_idx = find_prompt(state, tag_val)?;
                    Err(abort_to_prompt(state, prompt_idx, &[abort_val]))
                });
            }

            Instruction::CaptureComposable { dst, tag } => {
                return run.outside(move |state, base| {
                    let tag_val = state.reg_at(base, tag);
                    let prompt_idx = find_prompt(state, tag_val)?;
                    state.execution.await_destination(base, dst);
                    // `dst` is both where the continuation object goes and
                    // the hole it delivers into: invoking it makes *this*
                    // call return again, with the delivered value in place of
                    // the continuation.
                    //
                    // From capture to the write of the object, no safe point:
                    // the extents' vectors, and then the object, are in Rust
                    // alone until then (#945), asserted (#624).
                    let _window = AssertNoGc::new(state.heap());
                    let cont_tv = capture_delimited(state, prompt_idx, dst);
                    state.execution.set_top(base, dst, cont_tv);
                    Ok(None)
                });
            }

            // No pass emits it: the live invokes are `call_value`,
            // `tail_call_value` and `call_any`. Each form shares their path,
            // so that no second copy of an append or a jump can drift.
            Instruction::InvokeContinuation {
                cont,
                val,
                composable,
            } => {
                return run.outside(move |state, base| {
                    let cont_tv = state.reg_at(base, cont);
                    let deliver_val = state.reg_at(base, val);
                    if composable {
                        // Composable (delimited): append the captured frames.
                        // Having no `dst` operand to name a destination, it
                        // can only be the tail form.
                        return invoke_continuation_composable(
                            state,
                            cont_tv,
                            deliver_val,
                            exit_depth,
                        );
                    }
                    // Non-composable (call/cc): travel the winds and replace
                    // the stack. `step_wind_jump` makes the
                    // not-a-continuation check itself; repeating it here
                    // would only buy a second wording of the same error that
                    // no test can reach.
                    let window = AssertNoGc::new(state.heap());
                    step_wind_jump(state, cont_tv, deliver_val, WindStub::Push, window)?;
                    Err(park_escape(state, deliver_val))
                });
            }

            // ── Primitives ──────────────────────────────────────────────
            Instruction::CallPrimitive {
                func_id,
                link,
                ref args,
                dst,
                entry,
            } => enter_primitive!(func_id, entry, args, dst, |state, base| {
                let args = registers_at(state, base, args);
                exec_call_primitive(state, base, func_id, link, &args, dst, exit_depth)
            }),

            Instruction::CallPrimitiveDirect {
                func_id,
                ref args,
                dst,
                entry,
            } => enter_primitive!(func_id, entry, args, dst, |state, base| {
                let args = registers_at(state, base, args);
                exec_call_primitive_direct(state, base, func_id, &args, dst)
            }),

            // ── Inline primitive opcodes (Track P P3) ───────────────────
            Instruction::Add {
                a,
                b,
                dst,
                func_id,
                link,
            } => {
                let (x, y) = (get!(a), get!(b));
                inline_primitive!(func_id, link, dst, [x, y], {
                    if x.is_fixnum() && y.is_fixnum() {
                        // `None` on overflow, which the handler promotes.
                        x.fixnum_add(y)
                    } else {
                        flonum_op(heap, x, y, Heap::flonum_add)
                    }
                });
            }

            Instruction::Sub {
                a,
                b,
                dst,
                func_id,
                link,
            } => {
                let (x, y) = (get!(a), get!(b));
                inline_primitive!(func_id, link, dst, [x, y], {
                    if x.is_fixnum() && y.is_fixnum() {
                        x.fixnum_sub(y)
                    } else {
                        flonum_op(heap, x, y, Heap::flonum_sub)
                    }
                });
            }

            Instruction::Mul {
                a,
                b,
                dst,
                func_id,
                link,
            } => {
                let (x, y) = (get!(a), get!(b));
                inline_primitive!(func_id, link, dst, [x, y], {
                    if x.is_fixnum() && y.is_fixnum() {
                        x.fixnum_mul(y)
                    } else {
                        flonum_op(heap, x, y, Heap::flonum_mul)
                    }
                });
            }

            Instruction::Cons {
                a,
                b,
                dst,
                func_id,
                link,
            } => {
                let (x, y) = (get!(a), get!(b));
                inline_primitive!(func_id, link, dst, [x, y], Some(heap.alloc_pair(x, y)));
            }

            // Native pairs only: a boxed pair, and a type error, are the
            // handler's.
            Instruction::Car {
                src,
                dst,
                func_id,
                link,
            } => {
                let x = get!(src);
                inline_primitive!(func_id, link, dst, [x], {
                    x.is_pair().then(|| heap.car(x))
                });
            }

            Instruction::Cdr {
                src,
                dst,
                func_id,
                link,
            } => {
                let x = get!(src);
                inline_primitive!(func_id, link, dst, [x], {
                    x.is_pair().then(|| heap.cdr(x))
                });
            }

            Instruction::Cxr {
                path,
                src,
                dst,
                func_id,
                link,
            } => {
                let x = get!(src);
                inline_primitive!(func_id, link, dst, [x], {
                    let (mut at, mut path) = (x, path);
                    while path > 1 && at.is_pair() {
                        at = if path & 1 == 1 {
                            heap.car(at)
                        } else {
                            heap.cdr(at)
                        };
                        path >>= 1;
                    }
                    (path == 1).then_some(at)
                });
            }

            Instruction::Test {
                test,
                a,
                b,
                dst,
                func_id,
                link,
            } => test!(test, a, b, dst, func_id, link, |holds| {
                set!(dst, TaggedValue::boolean(holds))
            }),

            // A test and the `JumpUnless dst` after it, in one (the If arm in
            // pass 5): `dst` is written, since jumps into the next pc rely on
            // it, and then the branch taken, over the kept `JumpUnless` where
            // the test is true. Where the test cannot answer here, the
            // handler writes `dst`, or the rebound predicate's call does, and
            // the kept `JumpUnless` branches.
            Instruction::TestJumpUnless {
                test,
                a,
                b,
                dst,
                target,
                func_id,
                link,
            } => test!(test, a, b, dst, func_id, link, |holds| {
                set!(dst, TaggedValue::boolean(holds));
                if holds {
                    // SAFETY: the running instruction is this one.
                    unsafe { run.skip() };
                } else {
                    jump!(target);
                }
            }),

            // The compiler takes in only fixnum literals
            // (`primitive_operands`), so `imm.is_fixnum()` holds in each of
            // these: asserted, not asked again.
            Instruction::AddImm {
                a,
                imm,
                dst,
                func_id,
                link,
            } => {
                debug_assert!(imm.is_fixnum());
                let x = get!(a);
                inline_primitive!(func_id, link, dst, [x, imm], {
                    x.is_fixnum().then(|| x.fixnum_add(imm)).flatten()
                });
            }

            Instruction::SubImm {
                a,
                imm,
                dst,
                func_id,
                link,
            } => {
                debug_assert!(imm.is_fixnum());
                let x = get!(a);
                inline_primitive!(func_id, link, dst, [x, imm], {
                    x.is_fixnum().then(|| x.fixnum_sub(imm)).flatten()
                });
            }

            // An index out of bounds, a negative one among them, misses, and
            // the handler's message is used; so for a vector that is none.
            Instruction::VectorRef {
                v,
                i,
                dst,
                func_id,
                link,
            } => {
                let (vec, index) = (get!(v), get!(i));
                inline_primitive!(func_id, link, dst, [vec, index], {
                    if vec.is_vector() && index.is_fixnum() {
                        usize::try_from(index.as_fixnum_unchecked())
                            .ok()
                            .and_then(|i| heap.vector_get(vec, i))
                    } else {
                        None
                    }
                });
            }

            // Writes `dst ← unspecified`, matching the handler. Through the
            // funnel, counted at `vm_vector_set` (#708), which checks that
            // the holder is a vector and the index inside it.
            Instruction::VectorSet {
                v,
                i,
                val,
                dst,
                func_id,
                link,
            } => {
                let (vec, index, x) = (get!(v), get!(i), get!(val));
                inline_primitive!(func_id, link, dst, [vec, index, x], {
                    let at = index.as_fixnum().and_then(|i| usize::try_from(i).ok());
                    at.filter(|&i| {
                        // SAFETY: the instruction's operands, read from its
                        // registers: live words of this heap, and nothing
                        // collects while the store runs.
                        let (vec, x) = unsafe {
                            (
                                patina_core::Value::from_tagged(vec),
                                patina_core::Value::from_tagged(x),
                            )
                        };
                        heap.try_store(patina_core::MachineVectorElem(vec, i), x)
                    })
                    .map(|_| TaggedValue::UNSPECIFIED)
                });
            }

            Instruction::Nop => {}
        }
        if TRACED {
            return run.outside(|_, _| Ok(None));
        }
    }
}

/// What the compiled tier needs the whole machine for (#1441): to raise what a
/// helper of its code failed with, or else to compile the top frame's code, which
/// the loop then enters again.
#[cfg(feature = "jit")]
fn outside_compiled(state: &mut VmState) -> Step {
    match state.jit.as_mut().and_then(|jit| jit.failure.take()) {
        Some(Ok(error)) => return Err(super::control::eval_to_vm_error(error)),
        Some(Err(panic)) => resume_unwind(panic),
        None => {}
    }
    let frame = state.execution.top_frame().expect("no active frame");
    let code = state.code_ref(frame.desc)?;
    let heap = state.heap.borrow();
    if let Some(jit) = &mut state.jit {
        jit.compile(&heap, &state.primitive_registry, code);
    }
    Ok(None)
}

/// The most arguments a primitive's call takes from registers with nothing
/// allocated for them.
pub(crate) const INLINE_ARGS: usize = 16;

/// The values of the registers `args` of the top frame, whose window starts
/// at `base`.
fn registers_at(state: &VmState, base: usize, args: &[Reg]) -> Vec<TaggedValue> {
    args.iter().map(|&arg| state.reg_at(base, arg)).collect()
}

/// `op`'s answer for two flonums, `None` for any others: for an arithmetic
/// opcode whose operands are not both fixnums (5f.2, #1058). `op` is what the
/// registry's handler answers two flonums by, so the two answer alike. Out of
/// line because the dispatch loop holds no more than fixnums need: with the
/// flonums' code in it, `tak` took 3% more instructions.
#[inline(never)]
fn flonum_op<T>(
    heap: &Heap,
    x: TaggedValue,
    y: TaggedValue,
    op: impl FnOnce(&Heap, TaggedValue, TaggedValue) -> Option<T>,
) -> Option<T> {
    op(heap, x, y)
}

/// Whether `x < y`, of two fixnums or two flonums: `None` for any others.
#[inline(always)]
fn number_lt(heap: &Heap, x: TaggedValue, y: TaggedValue) -> Option<bool> {
    if x.is_fixnum() && y.is_fixnum() {
        return Some(x.fixnum_lt(y));
    }
    flonum_op(heap, x, y, Heap::flonum_lt)
}

/// Whether `x <= y`, as [`number_lt`] answers.
#[inline(always)]
fn number_le(heap: &Heap, x: TaggedValue, y: TaggedValue) -> Option<bool> {
    if x.is_fixnum() && y.is_fixnum() {
        return Some(x.fixnum_le(y));
    }
    flonum_op(heap, x, y, Heap::flonum_le)
}

/// Whether `x = y`, as [`number_lt`] answers.
#[inline(always)]
fn number_eq(heap: &Heap, x: TaggedValue, y: TaggedValue) -> Option<bool> {
    if x.is_fixnum() && y.is_fixnum() {
        return Some(x.fixnum_eq(y));
    }
    flonum_op(heap, x, y, Heap::flonum_eq)
}

fn no_free_variable(slot: u16) -> VmError {
    VmError::Runtime {
        message: format!("closure slot {slot} out of range"),
    }
}

fn not_a_cell(instruction: &str) -> VmError {
    VmError::Runtime {
        message: format!("{instruction}: not a MutableCell"),
    }
}

/// `StoreGlobal`'s store of `value` to operand `k`, where the cell it writes
/// holds a primitive, whose rebinding is marked first, or there is none.
fn store_global(
    state: &mut VmState,
    links: &LinkTable,
    k: LinkIdx,
    value: TaggedValue,
) -> Result<(), VmError> {
    let target = links.assignee(&state.heap.borrow(), k);
    let Some((cell, old)) = target else {
        return store_global_cold(state, links, k, value);
    };
    mark_if_shadowing_primitive_value(state, old, value);
    LinkTable::assign(&state.heap.borrow(), cell, value);
    Ok(())
}

/// `ResumeRaise`: what a raise still owes once its handler has returned into
/// its stub frame, whose window starts at `base`.
fn resume_raise(state: &mut VmState, base: usize) -> Result<(), VmError> {
    let exception = state.reg_at(base, raise_step::EXCEPTION);
    let continuable = state.reg_at(base, raise_step::CONTINUABLE);

    if continuable.is_truthy() {
        // R7RS 6.11: the handlers of the `raise-continuable` are in effect again
        // for the rest of the thunk's extent. They are what is left once the
        // running handler's link is off, wherever this frame stands by now:
        // resumed through a composable continuation, or re-entered through the
        // `handler-k` a declining `guard` clause invokes.
        state.execution.pop_handler(&state.heap.borrow());
        // The `Return` after this one delivers the handler's value as
        // the value of `(raise-continuable …)`.
        Ok(())
    } else {
        // R7RS 6.11: "If the handler returns, a secondary exception
        // is raised in the same dynamic environment as the handler."
        // That environment is the one standing right here: the handler that
        // returned is still the running one.
        let secondary = state.heap.borrow().alloc_exception(
            patina_core::ExceptionKind::Error,
            "exception handler returned from non-continuable exception".to_string(),
            vec![exception],
        );
        vm_raise_value(state, secondary, raise_step::RESULT, false)
    }
}

/// `ResumeComposableInvoke`: the rest of a composable invoke, taken from its
/// stub frame, whose window starts at `base`.
fn resume_composable_invoke_step(state: &mut VmState, base: usize) -> Result<(), VmError> {
    let cont = state.reg_at(base, invoke_step::CONT);
    let value = state.reg_at(base, invoke_step::VALUE);
    // Not `unwrap_or(0)`: this window is restored from a snapshot by
    // a re-entering continuation, so "the slot does not hold what I
    // wrote" is the failure this stub has, and a default conflates it
    // with a legitimate zero. `dst = 0` would deliver the resumed
    // computation into the invoke site's r0 — often a `MutableCell` —
    // with no message.
    let malformed = || VmError::Runtime {
        message: "composable invoke: stub register is not a fixnum".into(),
    };
    let dst = state
        .reg_at(base, invoke_step::DST)
        .as_fixnum()
        .ok_or_else(malformed)? as u16;
    let index = state
        .reg_at(base, invoke_step::INDEX)
        .as_fixnum()
        .ok_or_else(malformed)? as usize;
    let window = AssertNoGc::new(state.heap());
    state.execution.pop_frame();
    // Freed with its frame. `ResumeWindJump`'s window was once kept
    // when its frame popped, and copying that rule without its reason
    // is what made this leak: a jump's arrival *replaces* the
    // register file, so an un-freed window cost one travel; a
    // composable invoke *extends* it, so the window is stranded under
    // everything appended after it and is reclaimed only when the
    // enclosing frame returns — which for a tail-recursive loop of
    // invokes is never. Measured: 27 MB against `main`'s 10 at 400k
    // invokes, growing without bound. (A jump's stub frame now stays
    // for its whole travel, #714, so no window outlives its frame.)
    //
    // Safe because the four values are already in Rust locals, and
    // nothing between here and the next write of `cont` — into the
    // next step's window, or nowhere if this was the last — reaches a
    // GC safe point. Those live in `dispatch_loop`, one dispatch out.
    // `window`, opened before the pop, asserts it
    // (#624): `push_invoke_step` closes it once the next stub holds
    // `cont` and `value`, and the last step holds it until the
    // captured frames are appended. `dc` is `cont`'s head, read out
    // of its words (#945), and nothing reads it past the window.
    resume_composable_invoke(state, cont, value, dst, index, window)
}

/// The tracer's view of the instruction that runs next, before it does.
#[cold]
#[inline(never)]
fn trace_before(state: &VmState, tracer: &RefCell<crate::tracer::StepTracer>) {
    let frame = state.execution.top_frame().expect("no active frame");
    let heap = state.heap.borrow();
    let code = CodeRef::of(&heap, frame.desc).expect("a frame's code word");
    let links = heap.vm_code_links(frame.desc).expect("a loaded unit's");
    tracer.borrow_mut().pre_instruction_with_depth(
        state.execution.registers(),
        &frame,
        &code,
        &links,
        frame.pc,
        &code.instructions[frame.pc],
        state.execution.frame_count(),
    );
}

/// The tracer's view of what an instruction left.
#[cold]
#[inline(never)]
fn trace_after(state: &VmState, tracer: &RefCell<crate::tracer::StepTracer>) {
    tracer.borrow_mut().post_instruction(
        state.execution.registers(),
        state.execution.top_frame().as_ref(),
        &state.heap,
    );
}

// The steps of a continuation's transfer that read its head hold it, a
// struct of several words (#945), where 4e.4 held an `Rc` of its snapshot.
// Inlined in the dispatch function, the heads took a frame slot of it whose
// address LLVM kept in a register from its entry: one instruction more at
// every instruction dispatched, fib, call-self and loadconst +0.8 to 0.9%
// (#945). Each is a call out of line.

/// `ResumeComposableInvoke`'s step, once its stub frame is popped: push
/// the record whose `before` thunk returned, and run the next step or
/// append the captured frames. `window` is the arm's.
#[inline(never)]
fn resume_composable_invoke(
    state: &mut VmState,
    cont: TaggedValue,
    value: TaggedValue,
    dst: u16,
    index: usize,
    window: AssertNoGc,
) -> Result<(), VmError> {
    let dc = state
        .delimited_continuation(cont)
        .ok_or_else(|| VmError::TypeError {
            message: "ResumeComposableInvoke: not a delimited continuation".into(),
        })?;

    // The record is pushed only now, after its thunk returned: while
    // the thunk runs its extent is not entered, so a jump out of it
    // does not run the matching after-thunk.
    let (record, next) = {
        let heap = state.heap.borrow();
        (
            dc.dynamic_winds.get(&heap, index),
            dc.dynamic_winds.get(&heap, index + 1),
        )
    };
    let record = record.ok_or_else(|| VmError::Runtime {
        message: "composable invoke: entered wind record is gone".into(),
    })?;
    (state.execution).push_carried_wind(&state.heap.borrow(), record);

    match next {
        Some(next) => push_invoke_step(state, cont, value, dst, index + 1, next, window),
        None => finish_delimited_invoke(state, cont, &dc, value, dst),
    }
}

/// `ResumeWindJump`'s step, with the operands its stub frame holds: push
/// the record a `before` thunk entered, if `entering` names one, and take
/// the jump's next step. Answers what the arm parks, a transfer or an
/// escape, or the error the step raised. `window` is the arm's.
#[inline(never)]
fn resume_wind_jump(
    state: &mut VmState,
    target: TaggedValue,
    value: TaggedValue,
    entering: TaggedValue,
    window: AssertNoGc,
) -> VmError {
    match resume_wind_jump_step(state, target, value, entering, window) {
        Ok(parked) | Err(parked) => parked,
    }
}

#[inline(always)]
fn resume_wind_jump_step(
    state: &mut VmState,
    target: TaggedValue,
    value: TaggedValue,
    entering: TaggedValue,
    window: AssertNoGc,
) -> Result<VmError, VmError> {
    // A before-thunk's record is pushed only now, after it returned:
    // while the thunk runs, its extent is not entered, so a jump out
    // of the thunk does not run the matching after-thunk (Track L §6,
    // the row where a declining `guard` re-enters and `after` still
    // appears once). The head is read once, for this and for the step: pushing
    // the record leaves the target's words as they were.
    let head = state.full_continuation(target);
    if let Some(index) = entering.as_fixnum() {
        let cc = head.as_ref().ok_or_else(|| VmError::TypeError {
            message: "continuation jump: not a full continuation".into(),
        })?;
        let record =
            (cc.dynamic_winds.get(&state.heap.borrow(), index as usize)).ok_or_else(|| {
                VmError::Runtime {
                    // Unreachable: `index` was in range when the step
                    // was pushed, and a continuation's wind stack is
                    // immutable. Stated as an error rather than an
                    // `if let` with no `else`, because doing nothing
                    // here would leave `step_wind_jump` to pick the
                    // same record again — a silent infinite loop with
                    // side effects instead of a diagnosis.
                    message: "continuation jump: entered wind record is gone".into(),
                }
            })?;
        state.execution.push_entered_wind(record);
    }

    let cc = head.ok_or_else(|| VmError::TypeError {
        message: "continuation jump: not a full continuation".into(),
    })?;
    step_wind_jump_with(state, target, cc, value, WindStub::Reuse, window)?;
    // The step left no window behind it (#714).
    state.execution.debug_assert_windows_tile();
    // Whether that pushed the next thunk's frames or arrived and
    // replaced the stack, the loop that owns what is now on the stack
    // decides — the same signal every continuation invoke sends.
    Ok(park_escape(state, value))
}

/// `InvokeContinuation`'s composable form: read `cont_tv`'s head and
/// append its frames in the arm's tail position.
#[inline(never)]
fn invoke_continuation_composable(
    state: &mut VmState,
    cont_tv: TaggedValue,
    deliver_val: TaggedValue,
    exit_depth: Depth,
) -> Result<Option<TaggedValue>, VmError> {
    let dc = state
        .delimited_continuation(cont_tv)
        .ok_or_else(|| VmError::TypeError {
            message: "InvokeContinuation: not a delimited continuation".into(),
        })?;
    // The pop in `tail_invoke_delimited` frees the registers that
    // hold `cont_tv` and `deliver_val`.
    let window = AssertNoGc::new(state.heap());
    tail_invoke_delimited(state, cont_tv, dc, deliver_val, exit_depth, window)
}

/// A rebind that overwrites a primitive binding with a *different* value
/// must deoptimize every `CallPrimitive` site compiled against it, or
/// already-compiled callers would keep calling the old primitive.
///
/// Every Rust-side writer that can overwrite a global binding must mark the
/// primitive *before* replacing it. An assignment the unit's table resolves
/// no cell for, the `StoreGlobal` handler's by name (`store_global_cold`),
/// calls this, since it writes the binding `get` finds, which may be a
/// parent's or a visible scoped definition. A definition, the `Define`
/// handler's or a host's through `Backend::define_in` or the deprecated
/// `define`, goes through [`define_global`], which marks by the
/// environment's own binding. The import machinery in both this file and
/// `backend.rs` does the same job through `import_export` (PRD P8.1), which
/// compares the value before with the value after, since what an import
/// installs is a binding rather than a value they hold. Rebinding a name to
/// the value it already has is a no-op and does not deoptimize, so
/// re-importing a library never pays for this.
fn mark_if_shadowing_primitive(
    state: &mut VmState,
    globals: NamespaceView<'_>,
    name: &str,
    new_val: TaggedValue,
) {
    let Some(old) = globals.get(&state.heap, name) else {
        return;
    };
    mark_if_shadowing_primitive_value(state, old, new_val);
}

/// Define `name` as `value` in `env`: the `Define` handler's body, and a
/// host's definition through `Backend::define_in` or the deprecated
/// `define`, which marks as a program's does (#673).
///
/// A definition writes `env`'s own binding of the name, and a fast path
/// compiled in `env` stands on no other: `resolve_primitive_calls` leaves a
/// name `env` reaches through a parent or the name-only view of a scoped
/// definition to an ordinary call. So this marks the primitive that binding
/// held, if any, and only where code may rely on it (#1482,
/// [`NamespaceView::relied_on_value`]): a program that defines a name over an
/// import before it compiles a call of it gets a binding of its own, and
/// leaves its libraries' fast paths alone. A definition that gives `env` a
/// binding of its own marks nothing either: a host namespace that defines
/// `car` leaves the global `car`'s fast path alone. A read-through record is
/// in no slot, so a definition over it marks nothing either (#835,
/// condition 3). Nor is a definition a macro introduced, under the name the
/// compiler gave it (5c.9, #1055): no fast path stands on one.
pub(crate) fn define_global(
    state: &mut VmState,
    env: &Rc<Environment>,
    name: Rc<str>,
    value: TaggedValue,
) {
    let view = NamespaceView::of(env);
    // Read first: the mark takes `state` mutably.
    let old = view.relied_on_value(&state.heap.borrow(), &name);
    if let Some(old) = old {
        mark_if_shadowing_primitive_value(state, old, value);
    }
    view.define(&state.heap, name, value);
}

impl VmState {
    /// Mark the primitives whose names macros have taken since this was last
    /// called, as [`define_global`] marks one that a definition rebinds: the
    /// expander defines a macro, and not the machine, so it learns of one here
    /// (#1624). A call that was compiled for such a primitive then reads the name
    /// instead, and reports the keyword. Called before the program runs again:
    /// as code is loaded, and after an expansion whose failure it may catch.
    pub(crate) fn tell_of_keywords(&mut self) {
        let hidden = self.heap.borrow().take_hidden_primitives();
        for primitive in hidden {
            mark_primitive(self, primitive);
        }
    }
}

/// Value-taking core of [`mark_if_shadowing_primitive`], for callers that
/// already hold the binding's current value (the linked `StoreGlobal`'s
/// resolved cell, `LinkTable::assignee`; [`define_global`]) and need no name
/// lookup.
fn mark_if_shadowing_primitive_value(state: &mut VmState, old: TaggedValue, new_val: TaggedValue) {
    if old != new_val {
        mark_primitive(state, old);
    }
}

/// Mark `old` as shadowed, if it is a primitive.
fn mark_primitive(state: &mut VmState, old: TaggedValue) {
    let proc = state.heap.borrow().get_procedure(old);
    let Some(proc) = proc else { return };
    let Procedure::Primitive {
        qualified_name,
        registry_index,
        ..
    } = proc.as_ref();
    if let Some(form) = super::control::control_form(qualified_name) {
        state.mark_shadowed_control(form);
    }
    let index = state
        .primitive_registry
        .resolve_index_cached(qualified_name, registry_index);
    if let Some(index) = index {
        state.mark_shadowed_primitive(index);
    }
}

/// Import-path install: make `name` in `env` the library's binding of
/// `export`, marking the shadow bit when that rebinds a primitive (see
/// `mark_if_shadowing_primitive`). Both import-set resolvers (this file's and
/// `backend.rs`'s) funnel every binding they install through here, including
/// names transformed by `ImportSet::resolve_bindings`. Fresh library
/// environments find no existing binding and mark nothing, and nor does an
/// import over one that no compiled code relies on (#1482).
///
/// What gets installed is `Library::import_into`'s business — the binding
/// itself, not the value it held (#406) — so the value compared against is
/// read back afterwards rather than assumed.
pub(crate) fn import_export(
    state: &mut VmState,
    env: &Rc<Environment>,
    name: String,
    library: &Library,
    export: &str,
) {
    let view = NamespaceView::of(env);
    let old = view.relied_on_value(&state.heap.borrow(), &name);
    library.import_into(&state.heap, env, name.as_str(), export);
    mark_if_import_rebound(state, view, &name, old);
}

fn mark_if_import_rebound(
    state: &mut VmState,
    env: NamespaceView<'_>,
    name: &str,
    old: Option<TaggedValue>,
) {
    // Nothing was bound before — every install into a fresh
    // library environment — or nothing relies on it, so there is nothing to
    // have shadowed, and no reason to look the name up a second time.
    let Some(old) = old else { return };
    if let Some(new) = env.get(&state.heap, name) {
        mark_if_shadowing_primitive_value(state, old, new);
    }
}

/// What `test_support::read_an_unwritten_register` does (#714): on a fresh
/// machine, run hand-assembled code in which an activation first reads a
/// register it never wrote, one the window's earlier occupant wrote 99 into,
/// and answer what the read found.
#[cfg(feature = "test-support")]
pub(crate) fn read_an_unwritten_register(after: crate::test_support::Reuse) -> TaggedValue {
    use crate::test_support::Reuse;
    use crate::types::code_object::Arity;
    let stale = TaggedValue::fixnum(99);
    let code = |name: &str, num_regs, arity, instructions, constants| CodeObject {
        body: CodeBody {
            id: CodeObjectId::label(),
            name: Some(std::sync::Arc::from(name)),
            escaped: Default::default(),
            tier: Default::default(),
            instructions,
            num_regs,
            arity,
            num_free: 0,
            source_map: Vec::new(),
            register_roots: None,
        },
        links: patina_core::LinkTable::empty(),
        constants,
    };
    let mut state = VmState::on_a_fresh_heap();
    match after {
        Reuse::Call | Reuse::CallAfterACollection => {
            // One form calls a procedure that writes r2, and the next, whose
            // frame is where the first's was, one whose `Return` reads r2.
            let push_form = |state: &mut VmState, callee: Vec<Instruction>| {
                let callee = code(
                    "unwritten-control-callee",
                    3,
                    Arity::Fixed(0),
                    callee,
                    vec![],
                );
                let callee = state.load(callee);
                let closure = state.heap.borrow().alloc_vm_closure(callee, &[]);
                let form = state.load(code(
                    "unwritten-control-form",
                    1,
                    Arity::Fixed(0),
                    vec![
                        Instruction::LoadConst { dst: 0, idx: 0 },
                        Instruction::Call {
                            dst: 0,
                            func: 0,
                            args: Vec::new(),
                        },
                        Instruction::Return { val: 0 },
                    ],
                    vec![closure],
                ));
                let form = state.code_ref(form).expect("the control's code is loaded");
                let pushed = (state.execution).push_frame(form, CallFrame::NO_CLOSURE, 0);
                pushed.unwrap();
            };
            let writes = Instruction::LoadImmediate { dst: 2, val: stale };
            push_form(&mut state, vec![writes, Instruction::Return { val: 2 }]);
            let wrote = run_top_frame(&mut state).expect("the control's code runs");
            assert_eq!(wrote, stale);
            if let Reuse::CallAfterACollection = after {
                assert!(collect_for_loader(&mut state), "nothing defers it");
            }
            push_form(&mut state, vec![Instruction::Return { val: 2 }]);
        }
        Reuse::TailCall => {
            // A writes r2 and tail-calls B, whose `Return` reads r2.
            let b = state.load(code(
                "unwritten-control-b",
                3,
                Arity::Fixed(0),
                vec![Instruction::Return { val: 2 }],
                Vec::new(),
            ));
            let closure = state.heap.borrow().alloc_vm_closure(b, &[]);
            let a = state.load(code(
                "unwritten-control-a",
                3,
                Arity::Fixed(0),
                vec![
                    Instruction::LoadImmediate { dst: 2, val: stale },
                    Instruction::LoadConst { dst: 0, idx: 0 },
                    Instruction::TailCall {
                        func: 0,
                        args: Vec::new(),
                    },
                ],
                vec![closure],
            ));
            let a = state.code_ref(a).expect("the control's code is loaded");
            state
                .execution
                .push_frame(a, CallFrame::NO_CLOSURE, 0)
                .unwrap();
        }
        Reuse::SelfTailCall => {
            // C(self, first): the first activation writes r2 and calls
            // itself in tail position with `first` false; the second's
            // `Return` reads r2.
            let c = state.load(code(
                "unwritten-control-c",
                4,
                Arity::Fixed(2),
                vec![
                    Instruction::JumpUnless { cond: 1, target: 4 },
                    Instruction::LoadImmediate { dst: 2, val: stale },
                    Instruction::LoadImmediate {
                        dst: 3,
                        val: TaggedValue::FALSE,
                    },
                    Instruction::TailCall {
                        func: 0,
                        args: vec![0, 3],
                    },
                    Instruction::Return { val: 2 },
                ],
                Vec::new(),
            ));
            let closure = state.heap.borrow().alloc_vm_closure(c, &[]);
            let c = state.code_ref(c).expect("the control's code is loaded");
            let base = state.execution.push_frame(c, closure, 0).unwrap();
            state.execution.init_arg(base, 0, closure);
            state.execution.init_arg(base, 1, TaggedValue::TRUE);
        }
        Reuse::StubRestart => {
            // A stub frame whose first round kept r0 and wrote r1, started
            // on its next round, which keeps r0, in code whose `Return`
            // reads r1 before the round has written it.
            let first = state.load(code(
                "unwritten-control-first-round",
                2,
                Arity::Fixed(0),
                vec![Instruction::Return { val: 1 }],
                Vec::new(),
            ));
            let next = state.load(code(
                "unwritten-control-next-round",
                2,
                Arity::Fixed(0),
                vec![Instruction::Return { val: 1 }],
                Vec::new(),
            ));
            let first = state.code_ref(first).expect("the control's code is loaded");
            let next = state.code_ref(next).expect("the control's code is loaded");
            let base = state
                .execution
                .push_frame(first, CallFrame::NO_CLOSURE, 0)
                .unwrap();
            state.execution.set_top(base, 0, TaggedValue::fixnum(1));
            state.execution.set_top(base, 1, stale);
            state.execution.restart_stub(next, 1);
        }
    }
    run_top_frame(&mut state).expect("the control's code runs")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::code_object::Arity;

    /// Load `code` alone in the globals and answer its code (#942).
    /// Nothing roots the descriptor once this returns: push it.
    pub(super) fn load_ref(state: &mut VmState, code: CodeObject) -> CodeRef {
        let (desc, _window) = load_in_globals(state, code, Vec::new()).into_parts();
        state.code_ref(desc).unwrap()
    }

    /// A member of a unit that no `MakeClosure` reaches from its top is
    /// still placed after the code it makes closures of (#942 review), so
    /// that its constants hold that code's descriptor: here `a`, reached
    /// by nothing, makes a closure of `b`. Over several sets of labels, so
    /// that the map's order puts `a` first in some of them.
    #[test]
    fn a_member_the_top_does_not_reach_comes_after_the_code_it_makes_closures_of() {
        for _ in 0..16 {
            let top = code();
            let b = code();
            let mut a = code();
            a.instructions.insert(
                0,
                Instruction::MakeClosure {
                    dst: 0,
                    code: ClosureCode::label(b.id),
                    free_vars: Vec::new(),
                },
            );
            let (top_label, a_label, b_label) = (top.id, a.id, b.id);
            let pending: FxHashMap<CodeObjectId, CodeObject> = [top, a, b]
                .into_iter()
                .map(|code| (code.id, code))
                .collect();
            let order = post_order(&pending, top_label);
            assert_eq!(order.len(), 3, "each member once: {order:?}");
            let at = |label| order.iter().position(|&l| l == label).unwrap();
            assert!(at(b_label) < at(a_label), "b before a: {order:?}");
        }
    }

    /// Load `top` and `nested` as a unit linked in the machine's globals, as
    /// the backend's top level loads a program's form, with an empty literal
    /// pool: the tests' code holds no heap word a collection before the load
    /// could free.
    pub(super) fn load_in_globals(
        state: &mut VmState,
        top: CodeObject,
        nested: Vec<CodeObject>,
    ) -> LoadedUnit {
        let globals = Rc::clone(state.global_env());
        let literals = LiteralPool::new(&state.heap.borrow());
        state.load_unit(top, nested, &globals, literals)
    }

    /// A loaded unit's calls of primitives have their handlers (#1425), where
    /// the primitive takes the context and that many arguments, and there are
    /// no more of them than the loop stages. Without one a call answers the
    /// same, by the general way, so that nothing else would notice.
    #[test]
    fn a_loaded_units_calls_have_their_primitives_handlers() {
        let mut state = VmState::on_a_fresh_heap();
        let cases = [
            ("scheme.base/string-length", 1, true),
            ("scheme.base/string-length", 2, false),
            ("scheme.base/vector", INLINE_ARGS, true),
            ("scheme.base/vector", INLINE_ARGS + 1, false),
            // It may call its converter, so the machine makes the call.
            ("scheme.base/make-parameter", 1, false),
        ];
        let calls = cases.iter().flat_map(|&(name, count, _)| {
            let func_id = state.primitive_registry.resolve_index(name);
            let func_id = PrimitiveFnId(func_id.unwrap_or_else(|| panic!("{name}")) as u32);
            let (args, entry) = (|| vec![0; count].into(), PrimitiveEntry::default());
            [
                Instruction::CallPrimitive {
                    func_id,
                    link: 0,
                    args: args(),
                    dst: 0,
                    entry,
                },
                Instruction::CallPrimitiveDirect {
                    func_id,
                    args: args(),
                    dst: 0,
                    entry,
                },
            ]
        });
        let mut code = code();
        code.num_regs = 1;
        code.instructions = calls.chain([Instruction::Return { val: 0 }]).collect();
        code.links = Rc::new(patina_core::LinkTable::new(Box::new([Rc::from("a-name")])));
        let unit = load_in_globals(&mut state, code, Vec::new());
        let loaded = state.code_ref(unit.into_parts().0).expect("loaded");
        for (i, instruction) in loaded.instructions.iter().enumerate() {
            let (Instruction::CallPrimitive { entry, .. }
            | Instruction::CallPrimitiveDirect { entry, .. }) = instruction
            else {
                continue;
            };
            let (name, count, direct) = cases[i / 2];
            assert_eq!(
                entry.0.is_some(),
                direct,
                "{name} of {count}: {instruction:?}"
            );
        }
    }

    #[test]
    fn vm_state_basic() {
        let mut state = VmState::on_a_fresh_heap();
        let mut code = code();
        code.num_regs = 4;
        let code = load_ref(&mut state, code);
        let base = state
            .execution
            .push_frame(code, CallFrame::NO_CLOSURE, 0)
            .unwrap();
        // A header of five words, then the window (#908).
        assert_eq!(base, 5);
        assert_eq!(state.execution.registers().len(), 9);
        assert_eq!(state.execution.top_bytes(), 40 + 4 * 8);
        assert_eq!(state.execution.frame_count(), 1);
        state.execution.pop_frame();
        assert_eq!(state.execution.registers().len(), 0);
        assert_eq!(state.execution.frame_count(), 0);
    }

    /// Code that returns register 0, compiled by no one. It writes the
    /// register first, as compiled code does: a check build fills a pushed
    /// window with `DEAD_SLOT`, which a `Return` of an unwritten register
    /// would read (#714).
    pub(super) fn code() -> CodeObject {
        let instructions = vec![
            Instruction::LoadImmediate {
                dst: 0,
                val: TaggedValue::UNSPECIFIED,
            },
            Instruction::Return { val: 0 },
        ];
        CodeObject {
            body: CodeBody {
                id: CodeObjectId::label(),
                name: None,
                instructions,
                num_regs: 1,
                arity: Arity::Fixed(0),
                num_free: 0,
                source_map: Vec::new(),
                register_roots: None,
                escaped: Default::default(),
                tier: Default::default(),
            },
            links: LinkTable::empty(),
            constants: Vec::new(),
        }
    }

    /// A unit whose table names no global is linked too (#836): its table
    /// holds the namespace the unit was loaded in, which is all a unit of
    /// closures over locals alone has of it, now that closures hold no
    /// environment.
    #[test]
    fn load_unit_links_a_table_that_names_nothing() {
        let mut state = VmState::on_a_fresh_heap();
        let namespace = Rc::new(Environment::with_heap(&state.heap));
        let literals = LiteralPool::new(&state.heap.borrow());
        let id = state
            .load_unit(code(), Vec::new(), &namespace, literals)
            .id();
        let loaded = state.code_object(id).expect("loaded");
        let links = state.code_links(loaded.id);
        assert!(links.names().is_empty(), "no global operand");
        assert!(
            (links.namespace()).is_some_and(|linked| Rc::ptr_eq(linked, &namespace)),
            "linked in the namespace it was loaded in"
        );
    }

    /// The compile pipeline records the namespace it compiled a unit in,
    /// and `load_unit`'s link, in a debug build, refuses any other (#836):
    /// pass 5 resolved the unit's primitive calls and introduced names
    /// there. A unit links where it was compiled, in every build; a
    /// pipeline that recorded nothing would leave the check nothing to
    /// refuse.
    #[test]
    fn a_unit_is_refused_a_link_outside_the_namespace_it_was_compiled_in() {
        use patina_core::core_expr::{CoreExpr, CoreExprKind};
        use std::panic::{AssertUnwindSafe, catch_unwind};

        let mut state = VmState::on_a_fresh_heap();
        let compiled_in_globals = |state: &VmState| {
            let literals = patina_core::LiteralPool::new(&state.heap.borrow());
            let one = patina_core::Lit::immediate(TaggedValue::fixnum(1));
            let expr = CoreExpr::new(CoreExprKind::Literal(one));
            compile_with_qq_resolving(
                &expr,
                &literals,
                &state.heap,
                state.global_env(),
                state.primitive_registry(),
            )
            .expect("compiles")
        };

        let (top, nested) = compiled_in_globals(&state);
        let unit = load_in_globals(&mut state, top, nested);
        let linked_in = Rc::clone(state.code_links(unit.id()).namespace().expect("linked"));
        drop(unit.into_parts());
        assert!(Rc::ptr_eq(&linked_in, state.global_env()));

        let (top, nested) = compiled_in_globals(&state);
        let elsewhere = Rc::new(Environment::with_heap(&state.heap));
        let literals = LiteralPool::new(&state.heap.borrow());
        let refused = catch_unwind(AssertUnwindSafe(|| {
            drop(
                state
                    .load_unit(top, nested, &elsewhere, literals)
                    .into_parts(),
            );
        }));
        assert_eq!(
            refused.is_err(),
            cfg!(debug_assertions),
            "a debug build refuses the link, and only a debug build checks"
        );
    }

    /// A form's literal pool roots the literals' words from the form's
    /// compilation until `load_unit` has put its code in the store, where a
    /// collection traces the constants (#869): until then the words sit in a
    /// `CodeObject` that nothing traces, and the pool alone keeps them. So a
    /// collection between the compile and the load, with the machine's own
    /// roots and the heap's registered ones, keeps a pair that only the
    /// form's code names, and the form answers it. Every site that compiles
    /// and loads a form hands its pool to `load_unit`, which drops it once
    /// the store holds the code, so none can drop it in the window. With the
    /// pool dropped before the collection, as every site dropped it until
    /// #869, the pair is swept, and a debug or `gc-check` build panics on the
    /// stale word (#621).
    #[test]
    fn a_forms_pool_keeps_its_literals_until_its_code_is_loaded() {
        use patina_core::core_expr::{CoreExpr, CoreExprKind};
        use patina_core::heap::gc::collect_for_tests;

        let mut state = VmState::on_a_fresh_heap();
        let literals = patina_core::LiteralPool::new(&state.heap.borrow());
        // Fresh, so that nothing but the pool and then the code reaches it.
        let pair = (state.heap.borrow()).alloc_pair(TaggedValue::fixnum(7), TaggedValue::NULL);
        // SAFETY: allocated just now, and nothing has collected since.
        let quoted = unsafe { literals.add_word(pair) };
        let expr = CoreExpr::new(CoreExprKind::Quote(quoted));
        let (top, nested) = compile_with_qq_resolving(
            &expr,
            &literals,
            &state.heap,
            state.global_env(),
            state.primitive_registry(),
        )
        .expect("compiles");
        drop(expr);

        // The window: compiled, not yet loaded.
        collect_for_tests(&state.heap, &[&state]);

        let globals = Rc::clone(state.global_env());
        let unit = state.load_unit(top, nested, &globals, literals);
        #[expect(
            clippy::disallowed_methods,
            reason = "[test] a driver entry on a machine the test owns: the form's constant is in \
                      the loaded unit, and the test reads only the answer"
        )]
        let answer = execute(&mut state, unit).expect("runs");
        assert_eq!(answer, pair, "the form answers the pair it quoted");
        let heap = state.heap.borrow();
        assert_eq!(heap.car(answer), TaggedValue::fixnum(7));
        assert_eq!(heap.cdr(answer), TaggedValue::NULL);
    }

    /// A linked operand (#837), built by hand as 4b.10's switch will have
    /// the desugarer build one, reads and writes the record it links, never
    /// its spelling in the namespace the unit runs in, which binds `f` to
    /// something else: `(begin (set! f→lib (+ f→lib 10)) (cons f→lib f))`
    /// answers `(11 . 100)` and leaves the namespace's `f` alone. The
    /// library's namespace is dropped and a collection runs between the
    /// compile and the load, so only the form's pool keeps the record then,
    /// and only the unit's table once it is loaded.
    #[test]
    fn a_linked_operand_reads_and_writes_its_record_not_its_spelling() {
        use patina_core::core_expr::{CoreExpr, CoreExprKind};
        use patina_core::heap::gc::collect_for_tests;
        use patina_core::{Lit, ScopeId, ScopeSet};

        let mut state = VmState::on_a_fresh_heap();
        state.install_primitives();
        let globals = Rc::clone(state.global_env());
        globals.define(&state.heap, "f", TaggedValue::fixnum(100));
        let literals = patina_core::LiteralPool::new(&state.heap.borrow());
        let link = {
            let library = Rc::new(Environment::with_heap(&state.heap));
            library.define(&state.heap, "f", TaggedValue::fixnum(1));
            crate::compiler::link_to(&state.heap, &library, "f", &literals)
        };
        let scopes = ScopeSet::from_iter([ScopeId(600)]);
        let linked = || {
            CoreExpr::new(CoreExprKind::linked_var(
                Rc::from("f"),
                scopes.clone(),
                Some(link),
            ))
        };
        let call = |name: &str, args| {
            CoreExpr::new(CoreExprKind::App {
                func: Rc::new(CoreExpr::new(CoreExprKind::var(
                    Rc::from(name),
                    ScopeSet::new(),
                ))),
                args,
            })
        };
        let ten = CoreExpr::new(CoreExprKind::Literal(Lit::immediate(TaggedValue::fixnum(
            10,
        ))));
        let expr = CoreExpr::new(CoreExprKind::Begin(vec![
            CoreExpr::new(CoreExprKind::linked_set(
                Rc::from("f"),
                scopes.clone(),
                Rc::new(call("+", vec![linked(), ten])),
                Some(link),
            )),
            call(
                "cons",
                vec![
                    linked(),
                    CoreExpr::new(CoreExprKind::var(Rc::from("f"), ScopeSet::new())),
                ],
            ),
        ]));
        let (top, nested) = compile_with_qq_resolving(
            &expr,
            &literals,
            &state.heap,
            &globals,
            state.primitive_registry(),
        )
        .expect("compiles");
        drop(expr);
        collect_for_tests(&state.heap, &[&state]);

        let unit = state.load_unit(top, nested, &globals, literals);
        #[expect(
            clippy::disallowed_methods,
            reason = "[test] a driver entry on a machine the test owns: the record is in the \
                      loaded unit's table, and the test reads only the answer and a global"
        )]
        let answer = execute(&mut state, unit).expect("runs");
        let heap = state.heap.borrow();
        assert_eq!(heap.car(answer), TaggedValue::fixnum(11), "the library's f");
        assert_eq!(
            heap.cdr(answer),
            TaggedValue::fixnum(100),
            "the namespace's f"
        );
        drop(heap);
        assert_eq!(
            globals.get(&state.heap, "f"),
            Some(TaggedValue::fixnum(100))
        );
    }

    /// A pinned operand whose record's cell holds `UNBOUND` is never read
    /// or written by its spelling (#837, C2): `(set! f→pin 1)` and `f→pin`,
    /// run in a namespace that binds `f`, each answer an unbound `f` and
    /// leave the namespace's `f` alone, where an operand that fell back to
    /// its spelling would write or read it (#438's capture). The store
    /// reaches `store_global_cold`'s refusal, the read `read_cold`'s, through
    /// `load_global_cold`. A library's macro that writes a name its library
    /// does not bind makes such an operand (#1598).
    #[test]
    fn a_pinned_operand_over_an_unbound_cell_never_falls_back_to_its_spelling() {
        use patina_core::core_expr::{CoreExpr, CoreExprKind};
        use patina_core::{Lit, ScopeId, ScopeSet};

        let mut state = VmState::on_a_fresh_heap();
        state.install_primitives();
        let globals = Rc::clone(state.global_env());
        globals.define(&state.heap, "f", TaggedValue::fixnum(100));
        let scopes = ScopeSet::from_iter([ScopeId(601)]);
        let run = |state: &mut VmState, make: &dyn Fn(patina_core::Link) -> CoreExpr| {
            let literals = patina_core::LiteralPool::new(&state.heap.borrow());
            let link = patina_core::NoGcScope::with_cx(&state.heap, |cx| {
                literals.add_link(cx.unbound_link())
            });
            let (top, nested) = compile_with_qq_resolving(
                &make(link),
                &literals,
                &state.heap,
                &globals,
                state.primitive_registry(),
            )
            .expect("compiles");
            let unit = state.load_unit(top, nested, &globals, literals);
            #[expect(
                clippy::disallowed_methods,
                reason = "[test] a driver entry on a machine the test owns: the record is in the \
                          loaded unit's table, and the test reads only the error and a global"
            )]
            let answer = execute(state, unit);
            answer
        };

        let stored = run(&mut state, &|link| {
            CoreExpr::new(CoreExprKind::linked_set(
                Rc::from("f"),
                scopes.clone(),
                Rc::new(CoreExpr::new(CoreExprKind::Literal(Lit::immediate(
                    TaggedValue::fixnum(1),
                )))),
                Some(link),
            ))
        });
        assert!(
            matches!(&stored, Err(VmError::UnboundVariable { name }) if &**name == "f"),
            "the store: {stored:?}"
        );
        assert_eq!(
            globals.get(&state.heap, "f"),
            Some(TaggedValue::fixnum(100)),
            "the namespace's f, unwritten"
        );

        let read = run(&mut state, &|link| {
            CoreExpr::new(CoreExprKind::linked_var(
                Rc::from("f"),
                scopes.clone(),
                Some(link),
            ))
        });
        assert!(
            matches!(&read, Err(VmError::UnboundVariable { name }) if &**name == "f"),
            "the read: {read:?}"
        );
    }

    /// A slot that has used every generation stays empty, and the next code
    /// loaded takes a new slot, so no id is ever given out twice (#352).
    #[test]
    fn a_slot_whose_generations_have_run_out_is_not_given_out_again() {
        let mut state = VmState::on_a_fresh_heap();
        let first = load_in_globals(&mut state, code(), Vec::new()).id();
        state.release_unit_if_unescaped(first);
        assert_eq!(state.free_code_ids, vec![CodeObjectId::new(0, 1)]);

        // As if slot 0 had been given out every generation but its last.
        state.free_code_ids = vec![CodeObjectId::new(0, u32::MAX - 1)];
        let last = load_in_globals(&mut state, code(), Vec::new()).id();
        assert_eq!(last, CodeObjectId::new(0, u32::MAX - 1));
        state.release_unit_if_unescaped(last);
        assert!(
            state.free_code_ids.is_empty(),
            "slot 0 went back on the free list with {:?}",
            state.free_code_ids
        );

        let next = load_in_globals(&mut state, code(), Vec::new()).id();
        assert_eq!(next, CodeObjectId::new(1, 0));
        assert!(state.code_object(last).is_err());
    }

    /// The heap's count of code units, `(gc-stats)`'s `code-units` (#836),
    /// is the size of the table of units after each change to it: a load, a
    /// release as a form returns, and the code-release hook after a
    /// collection, which writes it once the units are gone (#943). `gc_vm.rs`' tests of the key compare its
    /// readings with each other, which a count off by a constant passes;
    /// this holds its value. A unit with a lambda's code nested in it counts
    /// once.
    #[test]
    fn the_heaps_count_of_code_units_is_the_tables_size() {
        use patina_core::heap::gc::collect_for_tests;
        let mut state = VmState::on_a_fresh_heap();
        let counts = |state: &VmState| (state.heap.borrow().code_units(), state.code_units.len());
        assert_eq!(counts(&state), (0, 0), "fresh");
        // The members of a unit share its one link table.
        let (top, mut member) = (code(), code());
        member.links = Rc::clone(&top.links);
        let nested = load_in_globals(&mut state, top, vec![member]).id();
        assert_eq!(counts(&state), (1, 1), "a unit with nested code loaded");
        let _ = load_in_globals(&mut state, code(), Vec::new());
        assert_eq!(counts(&state), (2, 2), "a second unit loaded");
        state.release_unit_if_unescaped(nested);
        assert_eq!(
            counts(&state),
            (1, 1),
            "the first let go as its form returned"
        );
        // Nothing holds the second unit's code, as after a form whose
        // closure a collection has freed: the hook lets it go after the
        // collection that finds its descriptor dead.
        collect_for_tests(&state.heap, &[&state]);
        state.absorb_dead_code();
        assert_eq!(
            counts(&state),
            (0, 0),
            "the second let go after a collection"
        );
    }

    /// An id outliving its code finds nothing, not the code that took its
    /// slot (#352): `code_object` answers an error for it before the slot is
    /// reused and after, and the code loaded into the slot answers its own
    /// id. Moved here from `tests/integration.rs`, which ran the stale id
    /// with `execute`, which takes a loaded unit now, not an id (#836).
    #[test]
    fn an_id_whose_code_has_gone_finds_nothing() {
        let mut state = VmState::on_a_fresh_heap();
        let gone = load_in_globals(&mut state, code(), Vec::new()).id();
        state.release_unit_if_unescaped(gone);
        assert!(
            state.code_object(gone).is_err(),
            "{gone:?} found, though its code was let go"
        );
        let current = load_in_globals(&mut state, code(), Vec::new()).id();
        assert_eq!(current.index(), gone.index(), "the slot is reused");
        assert!(
            state.code_object(gone).is_err(),
            "{gone:?} found, though its code was let go and {current:?} took its slot"
        );
        assert_eq!(
            state.code_object(current).map(|code| code.id).ok(),
            Some(current)
        );
    }

    /// The eager release first, the sweep after (#942, #943,
    /// `release_unit`): a finished form's unit that never escaped is let go
    /// with no collection, its body and link table taken out of its
    /// descriptor and dropped then, and the descriptor, poisoned, owns
    /// nothing. The sweep that frees the descriptor later finds nothing of
    /// its in the heap's code store, and the code-release hook takes
    /// nothing either: a check build's sweep refuses a freed descriptor
    /// that owns an entry.
    #[test]
    fn a_release_before_the_sweep_lets_each_body_go_once() {
        use patina_core::heap::gc::collect_for_tests;
        let mut state = VmState::on_a_fresh_heap();
        let unit = load_in_globals(&mut state, code(), Vec::new());
        let id = unit.id();
        let (desc, window) = unit.into_parts();
        drop(window);
        // The table the descriptor holds, and nothing else (#946).
        let table = Rc::downgrade(&state.code_links(id));
        assert_eq!(state.heap.borrow().vm_code_store_counts(), (1, 0));

        state.release_unit_if_unescaped(id);
        assert!(
            table.upgrade().is_none(),
            "the release let the body and the table go"
        );
        assert!(state.code_object(id).is_err());
        assert_eq!(state.heap.borrow().vm_code_store_counts(), (0, 0));
        assert!(
            state.code_ref(desc).is_err(),
            "the descriptor owns no body, and no read takes it for one"
        );
        assert!(state.heap.borrow().is_released_vm_code(desc));

        // The collection that frees the descriptor.
        collect_for_tests(&state.heap, &[&state]);
        assert_eq!(
            state.heap.borrow().vm_code_store_counts(),
            (0, 0),
            "the sweep found no entry of the freed descriptor's to take"
        );
        assert!(state.heap.borrow().take_dead_vm_code().is_empty());
        assert_eq!(state.loaded_code_objects(), 0);
        let next = load_in_globals(&mut state, code(), Vec::new()).id();
        assert_eq!(next.index(), id.index(), "the slot is given out once");
    }

    /// The machine's side of the poison check (#943): a finished form's
    /// unit released as never escaped, whose descriptor a root still holds
    /// — here the running code's slot, as a holder the escaped bit missed
    /// would leave it — is refused by a check build's collection, and
    /// passed over by a plain release build's.
    #[test]
    fn a_check_build_refuses_a_released_unit_a_root_still_names() {
        use patina_core::heap::gc::collect_for_tests;
        let mut state = VmState::on_a_fresh_heap();
        let unit = load_in_globals(&mut state, code(), Vec::new());
        let id = unit.id();
        let (desc, window) = unit.into_parts();
        drop(window);
        state.execution.set_running(desc);
        state.release_unit_if_unescaped(id);
        let collected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            collect_for_tests(&state.heap, &[&state]);
        }));
        let message = collected.err().map(|panic| {
            (panic.downcast_ref::<String>().cloned())
                .or_else(|| panic.downcast_ref::<&str>().map(|m| m.to_string()))
                .unwrap_or_default()
        });
        assert_eq!(
            message.is_some(),
            GC_CHECK,
            "refused in a check build, and only there: {message:?}"
        );
        if let Some(message) = message {
            assert!(
                message.contains("which the VM released at its form's end"),
                "{message}"
            );
        }
    }

    /// The sweep first, then the rest of the unit (#942, #943): a unit's
    /// top code, which makes a closure of its nested code, is found dead
    /// while a closure of the nested code lives. The unit escaped when the
    /// closure was made, so its form's end released nothing; the code-
    /// release hook empties the top code's slot after the collection that
    /// freed its descriptor, and keeps the unit, one member loaded. When the
    /// closure dies too, the next collection's hook lets the nested code and
    /// the unit go, and each body goes once.
    #[test]
    fn a_sweep_lets_each_member_of_an_escaped_unit_go_once() {
        use patina_core::heap::gc::collect_for_tests;
        let mut state = VmState::on_a_fresh_heap();
        let mut top = code();
        let mut nested = code();
        nested.links = Rc::clone(&top.links);
        top.instructions.insert(
            0,
            Instruction::MakeClosure {
                dst: 0,
                code: ClosureCode::label(nested.id),
                free_vars: Vec::new(),
            },
        );
        let unit = load_in_globals(&mut state, top, vec![nested]);
        let top = unit.id();
        drop(unit);
        let nested = state.code_units[&top].members[1];
        let nested_desc = state.code_desc(nested).unwrap();
        let table = Rc::downgrade(&state.code_links(top));
        let closure = (state.heap.borrow()).alloc_vm_closure(nested_desc, &[]);
        // What `MakeClosure` does beside the allocation.
        state.code_object(nested).unwrap().escaped.set();
        state.scratch_args.push(closure);
        state.release_unit_if_unescaped(top);
        assert!(state.code_object(top).is_ok(), "an escaped unit is kept");

        // Nothing roots the top code's descriptor.
        collect_for_tests(&state.heap, &[&state]);
        assert_eq!(
            state.heap.borrow().vm_code_store_counts(),
            (1, 1),
            "the nested code's entry, and the top code's body pending"
        );
        state.absorb_dead_code();
        assert_eq!(state.heap.borrow().vm_code_store_counts(), (1, 0));
        assert!(state.code_object(top).is_err(), "the top code let go");
        assert!(state.code_object(nested).is_ok(), "the nested code kept");
        assert_eq!(state.code_units[&top].loaded, 1);
        assert!(table.upgrade().is_some(), "the nested code holds the table");

        // The closure dies, and with it the nested code's descriptor.
        state.scratch_args.clear();
        collect_for_tests(&state.heap, &[&state]);
        state.absorb_dead_code();
        assert!(state.code_object(nested).is_err());
        assert!(!state.code_units.contains_key(&top), "the unit let go");
        assert!(
            table.upgrade().is_none(),
            "the hook let both bodies and the table go"
        );
        assert_eq!(state.heap.borrow().vm_code_store_counts(), (0, 0));
        assert_eq!(state.loaded_code_objects(), 0);
    }

    /// Whether an `AssertNoGc` window is open on `state`'s heap, as a poll
    /// would find it: in a check build, the poll's check panics. Always
    /// `false` in a plain release build, which keeps no count.
    fn a_window_is_open(state: &VmState) -> bool {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            state.assert_no_gc.assert_none_open()
        }))
        .is_err()
    }

    /// A loaded unit holds its window until it runs (#836;
    /// `docs/GC_DESIGN.md` §7, the window S1): while the `LoadedUnit` lives,
    /// a poll in a check build panics, and each of `execute` and
    /// `execute_nested` has closed it by the time its run polls, so the
    /// run, whose loop polls at its start and checks at every instruction,
    /// answers; a unit dropped unrun closes it too. That the window stays
    /// open up to the push of the unit's frame is for `gc_protocol.rs`'
    /// controls to show, which poll there (`test_support::PollInWindow`). A
    /// plain release build has no window to see.
    #[test]
    fn a_loaded_unit_holds_its_window_until_it_runs() {
        let mut state = VmState::on_a_fresh_heap();
        assert!(!a_window_is_open(&state), "none open before the load");

        let unit = load_in_globals(&mut state, code(), Vec::new());
        assert_eq!(a_window_is_open(&state), GC_CHECK, "open while held");
        #[expect(
            clippy::disallowed_methods,
            reason = "[test] a driver entry on a machine the test owns, whose sentinel-free code \
                      holds nothing the test reads afterwards"
        )]
        let ran = execute(&mut state, unit);
        assert!(ran.is_ok(), "execute: {ran:?}");
        assert!(!a_window_is_open(&state), "closed by execute");

        let unit = load_in_globals(&mut state, code(), Vec::new());
        assert_eq!(a_window_is_open(&state), GC_CHECK, "open while held");
        #[expect(
            clippy::disallowed_methods,
            reason = "[test] a nested loop, under its `NoGcScope`, which collects nothing"
        )]
        let ran = execute_nested(&mut state, unit, 0);
        assert!(ran.is_ok(), "execute_nested: {ran:?}");
        assert!(!a_window_is_open(&state), "closed by execute_nested");

        let unit = load_in_globals(&mut state, code(), Vec::new());
        assert_eq!(a_window_is_open(&state), GC_CHECK, "open while held");
        drop(unit);
        assert!(!a_window_is_open(&state), "closed when dropped");
    }

    /// The descriptor `eval_closure` answers holds the unit's window until
    /// its caller lets go of it (#836; `docs/GC_DESIGN.md` §7, the window
    /// S2): nothing roots the descriptor until it is written into the stub
    /// frame's `CALLEE` register, after which `set_suspension` drops the
    /// window. That it stays open up to that write is for `gc_protocol.rs`'
    /// `a_poll_before_an_evals_closure_is_written_panics_vm` to show. No
    /// closure is made (decision D4 on #782, #943). A plain release build
    /// has no window to see.
    #[test]
    fn an_eval_callee_holds_its_window_until_it_is_dropped() {
        let mut state = VmState::on_a_fresh_heap();
        let env = Rc::clone(state.global_env());
        let callee = eval_closure(&mut state, TaggedValue::fixnum(42), &env).expect("compiles");
        assert_eq!(a_window_is_open(&state), GC_CHECK, "open while held");
        let EvalCallee { callee, window } = callee;
        assert!(
            state.heap.borrow().vm_code_parts(callee).is_some(),
            "the unit's top code descriptor"
        );
        assert_eq!(a_window_is_open(&state), GC_CHECK, "open in its parts");
        drop(window);
        assert!(!a_window_is_open(&state), "closed when dropped");
    }

    /// A collection's sweep goes on at the polls of a loop with no driver,
    /// which collects nothing (5e.5, #1057): otherwise the poll word would
    /// read zero there, and each poll take the slow path, for as long as the
    /// loop ran.
    #[test]
    fn a_nested_loop_s_poll_runs_the_sweep_s_slices() {
        let mut state = VmState::on_a_fresh_heap();
        assert!(state.driver.is_none(), "no loop holds the driver");
        for site in [poll, collect_if_overdue] {
            state.mutator.post_sweep();
            assert!(state.mutator.poll_due());
            assert!(site(&mut state).is_ok());
            assert!(!state.mutator.poll_due(), "the slices are through");
        }
    }

    /// The poll checks for an open window first, before it asks whether
    /// anything is posted or whether the running loop holds the driver
    /// (#864): here nothing is posted and no loop holds the driver, so the
    /// poll would do nothing, and in a check build it panics in a window
    /// all the same. A check placed after either test would almost never
    /// run, which is why `AssertNoGcCount::assert_none_open` asks for one
    /// before the safe point; `gc_protocol.rs`' in-instruction control
    /// posts an interrupt and holds the driver, so it cannot tell. A plain
    /// release build checks nothing.
    #[test]
    fn a_poll_that_would_do_nothing_panics_in_a_window() {
        let mut state = VmState::on_a_fresh_heap();
        assert!(!state.mutator.poll_due(), "nothing posted");
        assert!(state.driver.is_none(), "no loop holds the driver");
        assert!(poll(&mut state).is_ok(), "no window open");

        let window = AssertNoGc::new(&state.heap);
        let polled =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| poll(&mut state).is_ok()));
        assert_eq!(
            polled.is_err(),
            GC_CHECK,
            "a poll in the window: {polled:?}"
        );
        drop(window);
        assert!(poll(&mut state).is_ok(), "the window closed");
    }

    /// A definition marks the primitive it rebinds only where the
    /// environment binds the name itself, the one binding a fast path
    /// compiled there stands on: a child's definition of a name its parent
    /// binds leaves the parent's fast path alone (#673). A host namespace's
    /// definition of a name only the global namespace binds is a namespace's
    /// fresh record, and marks nothing either (#835).
    #[test]
    fn a_definition_marks_only_the_environments_own_binding() {
        let mut state = VmState::on_a_fresh_heap();
        let global = Rc::clone(state.global_env());
        state.install_primitives();
        let car = state
            .primitive_registry
            .resolve_index("scheme.base/car")
            .expect("`car` is registered");
        #[expect(
            clippy::disallowed_methods,
            reason = "[test] a test of the marking, which runs no Scheme and so collects nothing"
        )]
        let child = Rc::new(Environment::child_frame(Rc::clone(&global)));
        define_global(&mut state, &child, Rc::from("car"), TaggedValue::fixnum(1));
        assert!(!state.is_primitive_shadowed(car));
        let host = state.heap.borrow().new_host_namespace(&global);
        let host = state.heap.borrow().held_environment(&host);
        define_global(&mut state, &host, Rc::from("car"), TaggedValue::fixnum(1));
        assert!(!state.is_primitive_shadowed(car));
        define_global(&mut state, &global, Rc::from("car"), TaggedValue::fixnum(1));
        assert!(state.is_primitive_shadowed(car));
    }

    /// A machine under a 2 MiB cap, with `frames` frames of 60,000 registers
    /// on its stack: 480,040 bytes each as the cap counts them, so two are
    /// under the soft limit of 1 MiB and three are in the reserve.
    fn capped_with_frames(frames: usize) -> VmState {
        let mut state = VmState::on_a_fresh_heap();
        state.set_stack_cap(2 << 20);
        let mut wide = code();
        wide.num_regs = 60_000;
        let wide = load_ref(&mut state, wide);
        for _ in 0..frames {
            state
                .execution
                .push_frame(wide, CallFrame::NO_CLOSURE, 0)
                .unwrap();
        }
        state
    }

    /// The limit a full continuation's arrival sets is the one it was
    /// captured under, not one read off the stack's height (#907): a
    /// snapshot that says the limit was armed arrives with it armed, above
    /// the soft limit too, where taking every stack above the limit for a
    /// handler's would open the reserve with no condition raised. No
    /// program in the suites captures one there, since every closure's
    /// entry is polled; this holds the rule itself.
    #[test]
    fn an_arrival_sets_the_limit_its_continuation_was_captured_under() {
        const CAP: usize = 2 << 20;
        const SOFT: usize = CAP - STACK_RESERVE;
        // The poll word holds a limit as an address (#908's 7c): read here
        // as the bytes from the stack's base.
        let limits = |state: &VmState| {
            let bytes = state.mutator.stack_limit() - state.execution.stack_address(0);
            (state.stack_reserve_open(), bytes)
        };

        // Above the soft limit.
        let mut state = capped_with_frames(3);
        assert!(state.execution.top_bytes() > SOFT);
        assert_eq!(limits(&state), (false, SOFT), "armed when built");
        state.stack_limit_after_arrival(false);
        assert_eq!(limits(&state), (false, SOFT), "captured armed: armed");
        assert!(
            matches!(poll(&mut state), Err(VmError::StackExhausted { .. })),
            "and the arrival's poll raises the condition"
        );
        assert_eq!(limits(&state), (true, CAP), "which opens the reserve");
        state.stack_limit_after_arrival(false);
        assert_eq!(
            limits(&state),
            (false, SOFT),
            "captured armed, from a handler"
        );
        state.stack_limit_after_arrival(true);
        assert_eq!(limits(&state), (true, CAP), "captured in a handler: open");
        assert!(poll(&mut state).is_ok(), "the handler has the reserve");

        // At or below it, the reserve is closed whatever the snapshot says.
        let mut state = capped_with_frames(2);
        assert!(state.execution.top_bytes() <= SOFT);
        state.stack_limit_after_arrival(true);
        assert_eq!(limits(&state), (false, SOFT));
        assert!(poll(&mut state).is_ok());
    }

    /// The landing an abort describes before it travels there keeps the
    /// reserve open only where cutting the live machine would
    /// (`rearm_stack_limit`): it is open now, and the stack under the
    /// prompt is above the soft limit.
    #[test]
    fn an_aborts_landing_keeps_the_reserve_only_above_the_soft_limit() {
        const SOFT: usize = (2 << 20) - STACK_RESERVE;
        let mut state = capped_with_frames(3);
        assert!(
            !state.stack_reserve_open_over(SOFT + 8),
            "armed: no landing opens the reserve"
        );
        assert!(matches!(
            poll(&mut state),
            Err(VmError::StackExhausted { .. })
        ));
        assert!(state.stack_reserve_open());
        assert!(state.stack_reserve_open_over(SOFT + 8));
        assert!(!state.stack_reserve_open_over(SOFT), "at the limit: armed");
        assert!(!state.stack_reserve_open_over(0));
        // What the path that cuts the machine in place answers for the same
        // two landings.
        state.rearm_stack_limit();
        assert!(state.stack_reserve_open(), "three frames: above the limit");
        state.execution.pop_frame();
        state.rearm_stack_limit();
        assert!(!state.stack_reserve_open(), "two frames: at or below it");
    }

    /// The cap a machine holds its stack to is the smaller of the one asked
    /// for and what its reservation holds (#908's 7c): where the system
    /// reserved less address space than the cap, the reservation's end is
    /// the cap, the soft limit is a reserve under that, and `(gc-stats)`'s
    /// `stack-limit` reads it. A cap the reservation holds is the cap.
    #[test]
    fn a_cap_past_the_reservation_is_held_to_the_reservation() {
        let mut state = VmState::on_a_fresh_heap();
        state.set_stack_cap(2 << 20);
        let held = state.execution.stack_capacity();
        assert!(((2 << 20)..(4 << 20)).contains(&held), "2 MiB, to a page");
        let limit =
            |state: &VmState| state.mutator.stack_limit() - state.execution.stack_address(0);

        state.arm_stack_cap(8 << 20);
        assert_eq!(state.stack_cap, held, "the reservation holds less");
        assert_eq!(
            state.mutator.stack_cap(),
            held,
            "and the statistic reads it"
        );
        assert_eq!(limit(&state), held - STACK_RESERVE);

        state.arm_stack_cap(held - 4096);
        assert_eq!(state.stack_cap, held - 4096, "a cap it holds is the cap");
        assert_eq!(state.mutator.stack_cap(), held - 4096);
        assert_eq!(limit(&state), held - 4096 - STACK_RESERVE);
    }

    /// A collection is an observation of the register stack (#909): what
    /// the machine does after one gives back the pages the stack has not
    /// reached since the collection before, the first MiB excepted, and
    /// `(gc-stats)`'s `committed-stack-bytes` reads what is left. So the
    /// pages of a recursion that has returned are held through the first
    /// collection and go at the second.
    #[test]
    fn a_collection_gives_back_the_pages_the_stack_has_not_reached_since_the_one_before() {
        let mut state = VmState::on_a_fresh_heap();
        state.set_stack_cap(8 << 20);
        let mut wide = code();
        wide.num_regs = 60_000;
        let wide = load_ref(&mut state, wide);
        for _ in 0..6 {
            state
                .execution
                .push_frame(wide, CallFrame::NO_CLOSURE, 0)
                .unwrap();
        }
        let deep = state.execution.stack_committed();
        assert!(deep >= 6 * 480_040, "six frames of 480,040 bytes");
        assert_eq!(state.mutator.stack_committed(), deep);
        for _ in 0..6 {
            state.execution.pop_frame();
        }
        state.after_collection();
        assert_eq!(state.execution.stack_committed(), deep, "the first: held");
        state.after_collection();
        assert_eq!(state.execution.stack_committed(), 1 << 20, "the second");
        assert_eq!(state.mutator.stack_committed(), 1 << 20);
    }

    /// A machine under a 2 MiB cap whose stack ends `under` bytes below
    /// it, a prompt recorded there, and one frame of `above` registers
    /// over the prompt.
    fn capped_with_a_prompt(under: usize, above: u16) -> (VmState, usize) {
        const CAP: usize = 2 << 20;
        let mut state = capped_with_frames(4);
        let push = |state: &mut VmState, num_regs: u16| {
            let mut frame = code();
            frame.num_regs = num_regs;
            let frame = load_ref(state, frame);
            state
                .execution
                .push_frame(frame, CallFrame::NO_CLOSURE, 0)
                .unwrap();
        };
        // A frame that takes the stack to `under` bytes below the cap.
        let filler = CAP - under - state.execution.top_bytes() - 40;
        assert_eq!(filler % 8, 0);
        push(&mut state, (filler / 8) as u16);
        assert_eq!(state.execution.top_bytes(), CAP - under);
        let prompt = state
            .execution
            .push_prompt(TaggedValue::TRUE, TaggedValue::FALSE, 0);
        push(&mut state, above);
        (state, prompt)
    }

    /// An abort lands on the stack under its prompt with the handler's
    /// stub on it, 64 bytes, which can be more than the frames it drops.
    /// A landing that would end past the cap is refused where the abort is
    /// made, as the stack's exhaustion, with nothing cut (#908's 7c): the
    /// catchable condition while the soft limit is armed, and the hard cap
    /// once a handler has the reserve. One that ends at the cap is made.
    #[test]
    fn an_abort_whose_landing_would_pass_the_cap_is_refused_before_anything_is_cut() {
        use super::super::control::abort_to_prompt;
        const CAP: usize = 2 << 20;

        // 48 bytes under the cap, and a frame of 48 over the prompt: the
        // stack is at the cap, and the stub is 16 bytes more than it drops.
        let (mut state, prompt) = capped_with_a_prompt(48, 1);
        assert_eq!(state.execution.top_bytes(), CAP);
        let held = |state: &VmState| (state.execution.top_bytes(), state.execution.prompts().len());
        let before = held(&state);
        let refused = abort_to_prompt(&mut state, prompt, &[TaggedValue::NULL]);
        assert!(
            matches!(refused, VmError::StackExhausted { .. }),
            "{refused:?}"
        );
        assert_eq!(held(&state), before, "nothing was cut");
        assert!(state.stack_reserve_open(), "the first exhaustion");
        let refused = abort_to_prompt(&mut state, prompt, &[TaggedValue::NULL]);
        assert!(
            matches!(refused, VmError::StackOverflow { .. }),
            "{refused:?}"
        );
        assert_eq!(held(&state), before);

        // 64 bytes under the cap: the landing ends at the cap, and the
        // abort is made.
        let (mut state, prompt) = capped_with_a_prompt(64, 3);
        assert_eq!(state.execution.top_bytes(), CAP);
        let parked = abort_to_prompt(&mut state, prompt, &[TaggedValue::NULL]);
        assert!(
            !matches!(
                parked,
                VmError::StackExhausted { .. } | VmError::StackOverflow { .. }
            ),
            "{parked:?}"
        );
        assert_eq!(
            held(&state),
            (CAP, 0),
            "cut to the prompt, with the stub on it"
        );
    }
}

#[cfg(all(test, feature = "jit"))]
mod compiled_tests;

#[cfg(test)]
mod continuation_object_tests;

#[cfg(test)]
mod trace_sentinel_tests;

#[cfg(test)]
mod capture_charge_tests;
