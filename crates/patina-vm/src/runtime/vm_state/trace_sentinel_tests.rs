//! Sentinel tests for the VM's root provider (#623).
//!
//! Each builds the record under test by a struct literal, so a new field
//! breaks the test as well as the trace that names it; puts a fresh value in
//! every field that can hold one; roots the VM state and nothing else;
//! collects; and checks every value survived (`patina_core::heap::sentinels`,
//! which names the field of one that did not). The collector is driven
//! directly, through `collect_for_tests`, as in `continuation_object_tests.rs`.
//!
//! Beside them, the test that the provider reports its slots where they live,
//! by a visitor that writes into each and puts it back (#682); the tests of
//! the walk of the frames (#906), which reports the registers a frame's map
//! keeps and clears the rest, at a collection and in a capture's copy; and the
//! tests of code liveness (#836, #943), each of which loads a unit, which
//! `load_unit` links in a namespace the test then drops, and puts the unit
//! in one place only, to show that a holder there keeps its code, its table,
//! its records and its namespace, through the descriptor that holds the
//! table, and that the code store alone keeps none of them.

use patina_core::ValueSlot;
use std::cell::RefCell;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use patina_core::environment::Environment;
use patina_core::heap::SharedHeap;
use patina_core::heap::gc::collect_for_tests;
use patina_core::heap::sentinels::{Sentinels, assert_freed};
use patina_core::tagged_value::TaggedValue;
use patina_core::{GcController, GcMode, Heap, LinkTable};
use patina_primitives::PrimitiveRegistry;
use rustc_hash::FxHashMap;

use super::super::control::{abort_step, resume_step};
use super::super::execution_state::{ExecutionState, ReturnFrame};
use super::{CaptureFrames, LoopDriver, LoopExit, VmState, execute, run_loop_until_outcome};
use crate::tracer::StepTracer;
use crate::types::code_object::{Arity, CodeBody, CodeObject, CodeRef, RegisterMaps};
use crate::types::continuation::{
    DynamicWindRecord, ExceptionHandler, Extent, PromptFrame, StackCopy, VmContinuation,
    VmDelimitedContinuation,
};
use crate::types::frame_stack::{Buffer, Frames};
use crate::types::{CallFrame, CodeObjectId, Depth, FrameStack, Instruction};

/// Code with these constants and nothing else.
fn code_holding(constants: Vec<TaggedValue>) -> Rc<CodeObject> {
    Rc::new(CodeObject {
        body: CodeBody {
            id: CodeObjectId::new(0, 0),
            name: None,
            instructions: Vec::new(),
            num_regs: 1,
            arity: Arity::Fixed(0),
            num_free: 0,
            source_map: Vec::new(),
            register_roots: None,
            escaped: Default::default(),
            tier: Default::default(),
        },
        constants,
        links: LinkTable::empty(),
    })
}

/// A frame for [`stack_of`] to push: its code, the word its header holds
/// for the code, the closure it runs, the pc it is suspended at, and how
/// many registers its window takes.
struct Frame {
    code: Rc<CodeObject>,
    desc: TaggedValue,
    closure: TaggedValue,
    pc: usize,
    num_regs: u16,
}

/// The code word of a frame of hand-built code that no descriptor holds
/// (#942): a fixnum, which a collection passes over and whose frame's
/// registers the walk keeps every one of, made of the code's address.
fn stand_in(code: &Rc<CodeObject>) -> TaggedValue {
    TaggedValue::fixnum((Rc::as_ptr(code) as usize >> 3) as i64)
}

/// `code`'s descriptor, made in `heap` with its constants, its link table
/// and a copy of its body, under its id as its unit (#942, #943, #946):
/// the walk of the frames reads a frame's maps from the body. Rooted by
/// nothing: the test puts it where it tests.
fn describe(heap: &Heap, code: &Rc<CodeObject>) -> TaggedValue {
    let constants = code.constants.clone().into_boxed_slice();
    let body: Box<dyn std::any::Any> = Box::new(code.body.clone());
    heap.alloc_vm_code(
        body,
        0,
        constants,
        code.id.0,
        Rc::clone(&code.links),
        code.body.num_free,
    )
}

/// A frame running `code` for the closure `closure`, which the frame holds
/// in a word of the stack, with one register, and a stand-in for its code
/// word.
fn frame(code: &Rc<CodeObject>, closure: TaggedValue) -> Frame {
    Frame {
        code: Rc::clone(code),
        desc: stand_in(code),
        closure,
        pc: 0,
        num_regs: 1,
    }
}

/// A frame running the loaded code `id`, whose descriptor `desc` the frame
/// holds as its code word, as a frame the machine pushes does.
fn frame_of(state: &VmState, (id, desc): (CodeObjectId, TaggedValue)) -> Frame {
    // A copy of the loaded body, for the push, which reads its registers:
    // the frame's code word is the descriptor, through which the walk reads
    // the body the store holds.
    let code = Rc::new(CodeObject {
        body: (*state.code_object(id).expect("loaded")).clone(),
        constants: Vec::new(),
        links: LinkTable::empty(),
    });
    Frame {
        desc,
        ..frame(&code, CallFrame::NO_CLOSURE)
    }
}

/// A register stack of `frames`, bottom first, whose windows hold
/// `registers` in order: each frame takes as many as its window has.
fn stack_of(registers: Vec<TaggedValue>, frames: Vec<Frame>) -> FrameStack {
    let mut stack = <FrameStack>::default();
    let mut registers = registers.into_iter();
    for frame in frames {
        let base = stack
            .push(
                CodeRef::hand_built(frame.desc, &frame.code),
                frame.closure,
                0,
                frame.num_regs,
                TaggedValue::NULL,
            )
            .expect("a vector grows");
        stack.set_pc(frame.pc);
        for slot in &stack.words()[base..base + frame.num_regs as usize] {
            slot.set(registers.next().expect("a register for each of a window's"));
        }
    }
    assert!(
        registers.next().is_none(),
        "a register outside every window"
    );
    stack
}

/// Every register of `stack`, bottom frame first: its words less its
/// frames' headers.
fn registers_of<B: Buffer>(stack: &FrameStack<B>) -> Vec<TaggedValue> {
    let mut windows: Vec<Vec<TaggedValue>> = stack
        .frames()
        .map(|f| {
            stack.words()[f.register_base..f.register_base + f.num_regs as usize]
                .iter()
                .map(ValueSlot::get)
                .collect()
        })
        .collect();
    windows.reverse();
    windows.concat()
}

/// The words of `stack` that hold values, where they live: each frame's
/// registers and then its closure, bottom frame first.
fn value_slots<B: Buffer>(stack: &FrameStack<B>) -> Vec<&ValueSlot> {
    let mut frames: Vec<Vec<&ValueSlot>> = stack
        .frames()
        .map(|f| {
            stack.words()[f.register_base..f.register_base + f.num_regs as usize]
                .iter()
                .chain(&stack.words()[f.register_base - 1..f.register_base])
                .collect()
        })
        .collect();
    frames.reverse();
    frames.concat()
}

/// A wind record whose thunks and handler are these values: the handler in
/// an extent made in `heap`, a vector the record alone holds (#944).
fn wind(
    heap: &Heap,
    before: TaggedValue,
    after: TaggedValue,
    handler: TaggedValue,
) -> DynamicWindRecord {
    DynamicWindRecord {
        id: 0,
        before,
        after,
        handlers: Extent::capture(
            heap,
            &[ExceptionHandler {
                handler,
                stack_depth: Depth::BASE,
            }],
        ),
    }
}

fn prompt(tag: TaggedValue, handler: TaggedValue) -> PromptFrame {
    PromptFrame {
        tag,
        stack_depth: Depth::BASE,
        handler,
        dst: 0,
        dynamic_wind_depth: 0,
        exception_handler_depth: 0,
        handlers_below: 0,
    }
}

fn handler(handler: TaggedValue) -> ExceptionHandler {
    ExceptionHandler {
        handler,
        stack_depth: Depth::BASE,
    }
}

fn collect(state: &VmState) {
    collect_for_tests(&state.heap, &[state]);
}

/// `VmState`, every field, and through it `ExecutionState` (registers,
/// frames, prompts, winds, handlers, the no-destination answer, the running
/// code), the frame's code descriptor's constants, the stubs' descriptors,
/// the globals and the step tracer's snapshots. A continuation is a heap
/// object since 4e.5 (#945), with a test of its own below. The code store and the
/// descriptors beside it are not roots (#942): the frame's code word keeps
/// its descriptor.
#[test]
fn every_vm_state_root_is_traced() {
    let shared: SharedHeap = patina_core::heap::new_shared_heap();
    let globals = Rc::new(Environment::with_heap(&shared));
    let heap = shared.borrow();
    let mut s = Sentinels::new(&heap);
    let h: &Heap = &heap;
    let register = s.pair(h, "ExecutionState.registers");
    let closure = s.object(h, "ExecutionState.frames: CallFrame.closure");
    let tag = s.vector(h, "ExecutionState.prompt_stack: PromptFrame.tag");
    let prompt_handler = s.string(h, "ExecutionState.prompt_stack: PromptFrame.handler");
    let before = s.pair(h, "ExecutionState.dynamic_winds: WindRecord.before");
    let after = s.vector(h, "ExecutionState.dynamic_winds: WindRecord.after");
    let wind_handler = s.string(h, "ExecutionState.dynamic_winds: WindRecord.handlers");
    let installed = s.object(h, "ExecutionState.exception_handlers");
    let kept = s.pair(h, "ExecutionState.exception_handlers: HandlerStack.extent");
    let answered = s.pair(h, "ExecutionState.answer");
    let escaping = s.pair(h, "VmState.pending_escape");
    let constant = s.vector(h, "a frame's code word: its descriptor's constants");
    let running = s.object(h, "ExecutionState.running");
    let stubs: Vec<TaggedValue> = [
        "VmState.wind_jump_code",
        "VmState.value_wind_code",
        "VmState.value_cwv_code",
        "VmState.invoke_step_code",
        "VmState.raise_step_code",
        "VmState.force_code",
    ]
    .into_iter()
    .map(|name| s.object(h, name))
    .collect();
    let aborts: Vec<TaggedValue> = (0..abort_step::SHAPES)
        .map(|i| s.object(h, format!("VmState.abort_handler_codes[{i}]")))
        .collect();
    let resume: Vec<TaggedValue> = (0..resume_step::VARIANTS)
        .map(|i| s.object(h, format!("VmState.resume_codes[{i}]")))
        .collect();
    let code = code_holding(vec![constant]);
    let desc = describe(h, &code);
    let global = s.string(h, "VmState.globals");
    let scratch = s.object(h, "VmState.scratch_args");
    let pre_regs = s.pair(h, "VmState.tracer: StepTracer.pre_regs");
    let pre_all_regs = s.vector(h, "VmState.tracer: StepTracer.pre_all_regs");
    let live_wind = wind(h, before, after, wind_handler);
    // The extent the handler stack keeps (#944), here one that holds a
    // handler the live stack does not.
    let kept_extent = Extent::capture(h, &[handler(kept)]);
    let mutator = Pin::clone(h.mutator());
    let instance = Rc::clone(h.instance());
    drop(heap);
    let assert_no_gc = patina_core::AssertNoGcCount::of(&shared);
    globals.define(&shared, "global", global);

    let mut state = VmState {
        execution: ExecutionState::from_parts(
            stack_of(
                vec![register],
                vec![Frame {
                    desc,
                    ..frame(&code, closure)
                }],
            ),
            vec![prompt(tag, prompt_handler)],
            vec![live_wind],
            vec![handler(installed)],
        ),
        pending_escape: Some(escaping),
        // Skipped: a library the registry keeps, or an error.
        pending_load: None,
        pending_transfer: false,
        reentry: Vec::new(),
        next_reentry: 1,
        reentry_kept: None,
        code_slots: Vec::new(),
        free_code_ids: Vec::new(),
        code_units: FxHashMap::default(),
        wind_jump_code: Some(stubs[0]),
        value_wind_code: Some(stubs[1]),
        value_cwv_code: Some(stubs[2]),
        abort_handler_codes: std::array::from_fn(|i| Some(aborts[i])),
        invoke_step_code: Some(stubs[3]),
        raise_step_code: Some(stubs[4]),
        raised_past_prompt: false,
        force_code: Some(stubs[5]),
        resume_codes: std::array::from_fn(|i| Some(resume[i])),
        parameter_set: None,
        globals,
        heap: shared,
        primitive_registry: Rc::new(PrimitiveRegistry::new()),
        shadowed_primitives: Vec::new(),
        shadowed_controls: 0,
        replaced_primitives: Vec::new(),
        #[cfg(feature = "jit")]
        jit: None,
        scratch_args: vec![scratch],
        tracer: Some(Rc::new(RefCell::new(StepTracer::holding(
            vec![pre_regs],
            vec![pre_all_regs],
        )))),
        library_registry: None,
        loader_registry: None,
        fs: Arc::new(patina_core::NativeFs),
        gc: RefCell::new(GcController::from_env()),
        mutator,
        instance,
        driver: None,
        assert_no_gc,
        stack_cap: usize::MAX,
        stack_soft: patina_core::Mutator::NO_LIMIT,
        stack_reserve_open: false,
    };
    state.execution.set_running(running);
    // A kept extent whose handler (`kept`) is not the live one
    // (`installed`), so that only the extent reaches it: that breaks
    // `HandlerStack`'s invariant, which its debug check asserts on reuse, so
    // nothing below may capture or push a wind record; the test only
    // collects.
    state.execution.keep_handlers_extent(kept_extent);
    // A value a callback answered to a call with no destination, taken
    // where the stack is this deep, which only the cell holds until it is
    // taken (`CallFrame::NO_RETURN`, #714).
    state.execution.mark_awaiting();
    state
        .execution
        .set_answer_floor(state.execution.depth().bytes());
    (state.execution)
        .return_into(ReturnFrame::Top, CallFrame::NO_RETURN, answered)
        .expect("a value delivered at the answer floor is taken");

    collect(&state);
    s.assert_survived(&state.heap.borrow());
}

/// Both kinds of continuation object, every part of the payload's layout
/// (#945): each object is rooted (in `scratch_args`), so the marker traces
/// its words, and nothing else reaches the values in them. Its head's three
/// extents, each a vector only it holds (#944), the wind's handlers a
/// vector only the wind record's words hold, and its copy of the stack, a
/// frame's register and closure; a full one's re-entry boundaries are
/// fixnums between the head and the copy, which shift the copy.
///
/// Run once with the payload's trace skipped (`trace_object_children`'s
/// arm visiting no word): every sentinel below is then reported freed.
#[test]
fn every_continuation_word_is_traced() {
    let mut state = VmState::on_a_fresh_heap();
    let shared = state.heap.clone();
    let heap = shared.borrow();
    let mut s = Sentinels::new(&heap);
    let h: &Heap = &heap;
    let full = [
        s.pair(h, "VmContinuation.registers"),
        s.object(h, "VmContinuation.frames: CallFrame.closure"),
        s.vector(h, "VmContinuation.dynamic_winds: WindRecord.before"),
        s.string(h, "VmContinuation.dynamic_winds: WindRecord.after"),
        s.pair(h, "VmContinuation.dynamic_winds: WindRecord.handlers"),
        s.vector(h, "VmContinuation.prompt_stack: PromptFrame.tag"),
        s.string(h, "VmContinuation.prompt_stack: PromptFrame.handler"),
        s.object(h, "VmContinuation.exception_handlers"),
    ];
    let delimited = [
        s.pair(h, "VmDelimitedContinuation.registers"),
        s.object(h, "VmDelimitedContinuation.frames: CallFrame.closure"),
        s.vector(
            h,
            "VmDelimitedContinuation.dynamic_winds: WindRecord.before",
        ),
        s.string(h, "VmDelimitedContinuation.dynamic_winds: WindRecord.after"),
        s.pair(
            h,
            "VmDelimitedContinuation.dynamic_winds: WindRecord.handlers",
        ),
        s.vector(h, "VmDelimitedContinuation.prompt_stack: PromptFrame.tag"),
        s.string(
            h,
            "VmDelimitedContinuation.prompt_stack: PromptFrame.handler",
        ),
        s.object(h, "VmDelimitedContinuation.exception_handlers"),
    ];
    // Each extent a vector of its own that only its snapshot holds (#944),
    // and the wind's handlers a vector that only its record's words hold.
    let extents = |h: &Heap,
                   [before, after, wind_handler, tag, prompt_handler, installed]: [TaggedValue;
                       6]| {
        let wind = wind(h, before, after, wind_handler);
        (
            Extent::capture(h, &[wind]),
            Extent::capture(h, &[prompt(tag, prompt_handler)]),
            Extent::capture(h, &[handler(installed)]),
        )
    };
    let [register, closure, rest @ ..] = full;
    let (winds, prompts, handlers) = extents(h, rest);
    let [d_register, d_closure, d_rest @ ..] = delimited;
    let (d_winds, d_prompts, d_handlers) = extents(h, d_rest);
    drop(heap);

    let code = code_holding(Vec::new());
    state.reentry = vec![3, 5];
    let stack = stack_of(vec![register], vec![frame(&code, closure)]);
    let full_ref = state.alloc_vm_continuation(
        VmContinuation {
            dynamic_winds: winds,
            prompt_stack: prompts,
            exception_handlers: handlers,
            // No hole in the window: the capture clears the register its
            // `deliver_reg` names (#906), and this one holds the sentinel.
            ..full_head(CallFrame::NO_RETURN)
        },
        CaptureFrames::Copy(&stack),
    );
    let stack = stack_of(vec![d_register], vec![frame(&code, d_closure)]);
    let delimited_ref = state.alloc_vm_delimited_continuation(
        VmDelimitedContinuation {
            dynamic_winds: d_winds,
            prompt_stack: d_prompts,
            exception_handlers: d_handlers,
            ..delimited_head(Some(CallFrame::NO_RETURN))
        },
        CaptureFrames::Copy(&stack),
    );
    state.scratch_args = vec![full_ref, delimited_ref];

    collect(&state);
    s.assert_survived(&state.heap.borrow());
    // The heads read back as they were written.
    let full = state
        .full_continuation(full_ref)
        .expect("a full continuation");
    assert_eq!(
        (full.dynamic_winds.word(), full.prompt_stack.word()),
        (winds.word(), prompts.word())
    );
    let heap = state.heap.borrow();
    let words = heap.vm_continuation_words(full_ref).unwrap();
    assert!(VmContinuation::reentry(words).eq([3, 5]));
}

// ----------------------------------------------------------------------------
// Slots (#682)
// ----------------------------------------------------------------------------

/// A visitor that writes a marker into every slot it is shown, remembering by
/// the slot's address what it held, and on its second pass puts that back.
#[derive(Default)]
struct Rewriter {
    /// Each slot shown, by its address: the word it held, and the marker
    /// written over it.
    slots:
        std::collections::HashMap<*const patina_core::HeapSlot, (patina_core::Word, TaggedValue)>,
    restoring: bool,
    /// Where the state's environments are queued, and never walked: the
    /// rewriter is shown the edge, not the namespace's slots.
    walks: patina_core::TreeWalks,
}

// SAFETY: test-only. Its first pass stores a fixnum core made (`to_word`)
// into every slot it is shown, the running code's and a frame's code word
// among them, which the first clause's per-slot identity does not allow:
// the test reads the markers back as values only, and its second pass puts
// back in every slot the word it loaded from that slot before anything runs
// the machine, whose top frame's cached code word `trace_frames` then
// reloads from the restored slot. It answers its own walk state, and lends
// no heap.
unsafe impl patina_core::GcSlotVisitor<patina_core::CoreModel> for Rewriter {
    fn slot(&mut self, slot: &patina_core::HeapSlot) {
        if self.restoring {
            slot.store(self.slots[&std::ptr::from_ref(slot)].0);
        } else {
            let marker = TaggedValue::fixnum(1_000 + self.slots.len() as i64);
            self.slots
                .insert(std::ptr::from_ref(slot), (slot.load(), marker));
            slot.store(marker.to_word());
        }
    }

    // Values by copy, which no visitor writes.
    fn pinned(&mut self, _word: patina_core::Word) {}

    fn host(&mut self, _id: patina_core::heap::HostId) {
        unreachable!("only the marker's object trace reports a host payload")
    }

    fn ephemeron(
        &mut self,
        _ephemeron: patina_core::Address,
        _key: &patina_core::HeapSlot,
        _datum: &patina_core::HeapSlot,
    ) {
        unreachable!("no root of the VM's is an ephemeron")
    }

    fn walks(&mut self) -> &mut patina_core::TreeWalks {
        &mut self.walks
    }
}

impl Rewriter {
    /// The marker `slot` was given: looked up by the cell's address, which
    /// is its slot's, since `Trace` reports a cell in place.
    fn marker(&self, at: *const patina_core::HeapSlot) -> TaggedValue {
        self.slots.get(&at).expect("the slot was reported").1
    }
}

/// The VM reports its registers and its frames' closures where they live:
/// a visitor that writes into each slot it is shown changes the VM's own
/// state, and puts it back. The other providers, the tree-walker's, the
/// library registry and the step tracer, report every value pinned.
///
/// The live stack reports each frame's code word (once for a run of
/// frames that share it, #983), closure and registers, and no other word
/// of a header: the walk reads those to find the next frame. The running
/// code's slot is reported too (#942). A captured
/// continuation reports nothing: it is a heap object since 4e.5 (#945),
/// whose words the marker visits as values, and which the VM's state only
/// holds. Until then its copy, in a weak table, reported its every word
/// as a slot (#908).
#[test]
fn every_slot_the_vm_reports_is_where_its_value_lives() {
    use patina_core::{RootPass, RootProvider};
    let fixnum = TaggedValue::fixnum;
    let mut state = VmState::on_a_fresh_heap();
    let code = code_holding(Vec::new());
    state.execution = ExecutionState::from_parts(
        // Both registers are its window: the walk of the frames reports a
        // window's registers (#906).
        stack_of(
            vec![fixnum(1), fixnum(2)],
            vec![Frame {
                num_regs: 2,
                ..frame(&code, fixnum(3))
            }],
        ),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    let values = |state: &VmState| {
        let mut values = Vec::new();
        for_each_slot(state, |_, value| values.push(value));
        values
    };
    let held = values(&state);
    // The registers and the closure.
    let of_values: Vec<_> = (value_slots(state.execution.stack()).into_iter())
        .map(ValueSlot::get)
        .collect();
    assert_eq!(of_values, (1..=3).map(fixnum).collect::<Vec<_>>());
    // Three live slots, and the live frame's code word and the running
    // code's slot (#942).
    assert_eq!(held.len(), 3 + 2);

    let mut rewriter = Rewriter::default();
    state.trace_roots(RootPass::Major, &mut rewriter);
    assert_eq!(
        rewriter.slots.len(),
        held.len(),
        "every slot, and each once"
    );
    for_each_slot(&state, |at, value| assert_eq!(value, rewriter.marker(at)));

    rewriter.restoring = true;
    state.trace_roots(RootPass::Major, &mut rewriter);
    assert_eq!(values(&state), held);
}

/// Every slot the VM reports, read through the state that owns it, as its
/// address and its value: the live registers, frames' closures and the one
/// live frame's code word, and the running code's slot.
fn for_each_slot(state: &VmState, mut each: impl FnMut(*const patina_core::HeapSlot, TaggedValue)) {
    let live = state.execution.stack();
    // The live frame's code word, three below its first register (#942).
    let code_word = &live.words()[live.base() - 3];
    for slot in (value_slots(live).into_iter()).chain([code_word]) {
        each(std::ptr::from_ref(slot).cast(), slot.get());
    }
    let running = state.execution.running_slot();
    each(std::ptr::from_ref(running).cast(), running.get());
}

// ----------------------------------------------------------------------------
// The walk of the frames (#906)
// ----------------------------------------------------------------------------

/// What the walk writes into a register its frame's map calls dead
/// (`gc_roots::RETIRED`), spelled out again here, so that a test says what
/// a reader of the register finds in each build.
fn retired() -> TaggedValue {
    if patina_core::GC_CHECK {
        TaggedValue::DEAD_SLOT
    } else {
        TaggedValue::UNSPECIFIED
    }
}

/// Code of `num_regs` registers whose frame, suspended at pc `n`, keeps the
/// registers `maps[n]` names, bit `r % 64` of word `r / 64` for register
/// `r`: as pass 5 lays a unit's maps out, one table of maps padded to the
/// widest, and an index of one entry a pc, the pc past the end included.
fn mapped_code(num_regs: u16, maps: &[&[u64]]) -> Rc<CodeObject> {
    let width = maps.iter().map(|map| map.len()).max().expect("a map");
    let mut table = Vec::new();
    for map in maps {
        table.extend_from_slice(map);
        table.resize(table.len() + width - map.len(), 0);
    }
    let index = (0..maps.len() as u16).collect();
    Rc::new(CodeObject {
        body: CodeBody {
            id: CodeObjectId::label(),
            instructions: vec![Instruction::Nop; maps.len() - 1],
            num_regs,
            register_roots: Some(RegisterMaps::from_parts(index, Arc::from(table), width)),
            ..code_holding(Vec::new()).body.clone()
        },
        ..(*code_holding(Vec::new())).clone()
    })
}

/// A frame of `code` suspended at `pc`, whose window is `num_regs`
/// registers, and whose code word is `desc`, a descriptor of `code` the
/// walk reads its maps through (#943), or a stand-in for hand-built code.
fn suspended(code: &Rc<CodeObject>, desc: TaggedValue, pc: usize, num_regs: u16) -> Frame {
    Frame {
        pc,
        num_regs,
        desc,
        ..frame(code, CallFrame::NO_CLOSURE)
    }
}

/// A pair nothing but the place a test puts it reaches, and no sentinel:
/// the test shows it freed.
fn garbage(heap: &Heap) -> TaggedValue {
    heap.alloc_pair(TaggedValue::fixnum(-2), TaggedValue::NULL)
}

/// Every register of the machine, in order.
fn register_values(state: &VmState) -> Vec<TaggedValue> {
    registers_of(state.execution.stack())
}

/// The walk of the frames under a map (#906, `PRD/GC_PRD.md` §11.1,
/// invariant 3): two frames of one code, each at a pc of its own, so each
/// read against its own map and its own window. A register the map keeps
/// holds a sentinel only it reaches, which survives; a register the map
/// calls dead holds a value only it reaches, which the collection frees
/// while the frame is still on the stack; and the dead register is cleared,
/// not passed over, so it no longer names what was freed.
#[test]
fn a_frame_s_live_registers_are_kept_and_its_dead_ones_cleared() {
    let mut state = VmState::on_a_fresh_heap();
    let shared = state.heap.clone();
    let heap = shared.borrow();
    let mut s = Sentinels::new(&heap);
    let h: &Heap = &heap;
    // At pc 1 a frame keeps r0 and r2; at pc 2, r1 alone.
    let code = mapped_code(3, &[&[0b111], &[0b101], &[0b010]]);
    let desc = describe(h, &code);
    let lower = [
        s.pair(h, "the lower frame's r0, which its map keeps"),
        garbage(h),
        s.vector(h, "the lower frame's r2, which its map keeps"),
    ];
    let upper = [
        garbage(h),
        s.string(h, "the upper frame's r1, which its map keeps"),
        garbage(h),
    ];
    drop(heap);
    state.execution = running(
        lower.iter().chain(&upper).copied().collect(),
        vec![suspended(&code, desc, 1, 3), suspended(&code, desc, 2, 3)],
    );

    collect(&state);
    let heap = state.heap.borrow();
    s.assert_survived(&heap);
    assert_eq!(state.execution.frame_count(), 2, "both frames live");
    for (dead, what) in [
        (lower[1], "the lower frame's r1, which its map calls dead"),
        (upper[0], "the upper frame's r0, which its map calls dead"),
        (upper[2], "the upper frame's r2, which its map calls dead"),
    ] {
        assert_freed(&heap, dead, what);
    }
    assert_eq!(
        register_values(&state),
        [
            lower[0],
            retired(),
            lower[2],
            retired(),
            upper[1],
            retired()
        ],
        "each dead register is overwritten, and no longer names what the collection freed"
    );
}

/// A window wider than one map word, and wider than its code's map: a map
/// is `width` words, register `r` its bit `r % 64` of word `r / 64`, and a
/// register past the map's words is dead. No frame has such a window since
/// a tail call gives back the registers its callee does not need (#1410).
#[test]
fn a_window_wider_than_its_map_is_cleared_past_the_map() {
    let mut state = VmState::on_a_fresh_heap();
    let shared = state.heap.clone();
    let heap = shared.borrow();
    let mut s = Sentinels::new(&heap);
    let h: &Heap = &heap;
    // Two words: r0, r63, r64 and r65 kept, of a window of 130 registers.
    let code = mapped_code(66, &[&[1 | 1 << 63, 0b11]]);
    let desc = describe(h, &code);
    let mut registers = vec![TaggedValue::NULL; 130];
    for (reg, field) in [
        (0, "r0, the first word's first bit"),
        (63, "r63, the first word's last bit"),
        (64, "r64, the second word's first bit"),
        (65, "r65, the second word's second bit"),
    ] {
        registers[reg] = s.pair(h, field);
    }
    let dead = [1, 62, 66, 127, 128, 129];
    for reg in dead {
        registers[reg] = garbage(h);
    }
    drop(heap);
    let held = registers.clone();
    state.execution = running(registers, vec![suspended(&code, desc, 0, 130)]);

    collect(&state);
    let heap = state.heap.borrow();
    s.assert_survived(&heap);
    for reg in dead {
        assert_freed(
            &heap,
            held[reg],
            &format!("r{reg}, which the map calls dead"),
        );
    }
    let expected: Vec<_> = (0..130)
        .map(|reg| match reg {
            0 | 63 | 64 | 65 => held[reg],
            _ => retired(),
        })
        .collect();
    assert_eq!(register_values(&state), expected);
}

/// A check build refuses a map that names a register holding `DEAD_SLOT`
/// (#1410): the frame never wrote it, or an earlier map called it dead, and
/// the frame would go on to read it. A stub's map names every register,
/// written or not, and is not asked; nor is the map that a unit of too many
/// falls back to, one of a table of others.
#[test]
fn a_map_that_names_an_unwritten_register_is_refused() {
    if !patina_core::GC_CHECK {
        return;
    }
    let walk = |code: &Rc<CodeObject>| {
        let mut state = VmState::on_a_fresh_heap();
        let desc = describe(&state.heap.borrow(), code);
        let registers = vec![TaggedValue::fixnum(1), TaggedValue::DEAD_SLOT];
        state.execution = running(registers, vec![suspended(code, desc, 1, 2)]);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| collect(&state)))
            .err()
            .map(|panic| *panic.downcast::<String>().expect("a formatted message"))
    };
    assert_eq!(walk(&mapped_code(2, &[&[0b11], &[0b01]])), None);
    let mut stub = (*mapped_code(2, &[&[0b01], &[0b11]])).clone();
    stub.body.register_roots = Some(RegisterMaps::all_live(1));
    assert_eq!(walk(&Rc::new(stub)), None);
    assert_eq!(walk(&mapped_code(2, &[&[0b01], &[u64::MAX]])), None);
    let message = walk(&mapped_code(2, &[&[0b01], &[0b11]])).expect("refused");
    assert!(
        message.contains("names r1, which holds DEAD_SLOT"),
        "{message}"
    );
}

/// A capture clears its copy by the same walk (#906, `PRD/GC_PRD.md` §13):
/// the registers the snapshot's frames' maps call dead, and its hole, the
/// register of its top frame `deliver_reg` names, which the map keeps as a
/// call's destination and the capture clears all the same. What only they
/// reached is freed while the continuation lives, and what the maps keep
/// survives through the snapshot alone.
#[test]
fn a_full_capture_clears_its_copy_s_dead_registers_and_its_hole() {
    let mut state = VmState::on_a_fresh_heap();
    let shared = state.heap.clone();
    let heap = shared.borrow();
    let mut s = Sentinels::new(&heap);
    let h: &Heap = &heap;
    // At pc 1 a frame keeps r0 and r2, and at pc 2 all three.
    let code = mapped_code(3, &[&[0b111], &[0b101], &[0b111]]);
    let desc = describe(h, &code);
    let kept = [
        s.pair(h, "VmContinuation.registers: the lower frame's r0"),
        s.vector(h, "VmContinuation.registers: the lower frame's r2"),
        s.string(h, "VmContinuation.registers: the top frame's r0"),
        s.object(h, "VmContinuation.registers: the top frame's r2"),
    ];
    let (dead, hole) = (garbage(h), garbage(h));
    drop(heap);
    let registers = vec![kept[0], dead, kept[1], kept[2], hole, kept[3]];
    let stack = stack_of(
        registers,
        vec![suspended(&code, desc, 1, 3), suspended(&code, desc, 2, 3)],
    );
    // The hole: the top frame's r1, which its map keeps.
    let continuation = state.alloc_vm_continuation(full_head(1), CaptureFrames::Copy(&stack));
    let copy = {
        let heap = state.heap.borrow();
        copy_registers(VmContinuation::stack(
            heap.vm_continuation_words(continuation).unwrap(),
        ))
    };
    // What a register that waits for a value holds.
    let hole_filled = TaggedValue::UNSPECIFIED;
    assert_eq!(
        copy,
        [kept[0], retired(), kept[1], kept[2], hole_filled, kept[3]],
        "the dead register and the hole are cleared in the copy, at the capture"
    );
    state.execution = running(vec![continuation], Vec::new());

    collect(&state);
    let heap = state.heap.borrow();
    s.assert_survived(&heap);
    assert_freed(
        &heap,
        dead,
        "the lower frame's r1, which its map calls dead",
    );
    assert_freed(&heap, hole, "the hole, the top frame's r1");
}

/// As the full capture's, for a delimited one, whose frames are a stack of
/// their own. Its top frame runs hand-built code, which has no map and
/// keeps every register but the hole.
#[test]
fn a_delimited_capture_clears_its_copy_from_its_base() {
    let mut state = VmState::on_a_fresh_heap();
    let shared = state.heap.clone();
    let heap = shared.borrow();
    let mut s = Sentinels::new(&heap);
    let h: &Heap = &heap;
    let code = mapped_code(3, &[&[0b111], &[0b110]]);
    let desc = describe(h, &code);
    let unmapped = code_holding(Vec::new());
    let kept = [
        s.pair(h, "VmDelimitedContinuation.registers: the lower frame's r1"),
        s.vector(h, "VmDelimitedContinuation.registers: the lower frame's r2"),
        s.string(h, "VmDelimitedContinuation.registers: the top frame's r0"),
    ];
    let (dead, hole) = (garbage(h), garbage(h));
    drop(heap);
    let registers = vec![dead, kept[0], kept[1], kept[2], hole];
    let stack = stack_of(
        registers,
        vec![
            suspended(&code, desc, 1, 3),
            suspended(&unmapped, stand_in(&unmapped), 0, 2),
        ],
    );
    let continuation =
        state.alloc_vm_delimited_continuation(delimited_head(Some(1)), CaptureFrames::Copy(&stack));
    let copy = {
        let heap = state.heap.borrow();
        copy_registers(VmDelimitedContinuation::stack(
            heap.vm_delimited_continuation_words(continuation).unwrap(),
        ))
    };
    // What a register that waits for a value holds.
    let hole_filled = TaggedValue::UNSPECIFIED;
    assert_eq!(
        copy,
        [retired(), kept[0], kept[1], kept[2], hole_filled],
        "the dead register and the hole are cleared in the copy, at the capture"
    );
    state.execution = running(vec![continuation], Vec::new());

    collect(&state);
    let heap = state.heap.borrow();
    s.assert_survived(&heap);
    assert_freed(
        &heap,
        dead,
        "the lower frame's r0, which its map calls dead",
    );
    assert_freed(&heap, hole, "the hole, the top frame's r1");
}

// ----------------------------------------------------------------------------
// Code liveness, and the link tables descriptors trace (#836, #943)
// ----------------------------------------------------------------------------

/// The two values a unit's linked table keeps: `x`, which the table links,
/// through its entry, the record and its cell; and `y`, which only the
/// namespace binds, through the namespace the table was linked in.
fn linked_values(heap: &Heap, s: &mut Sentinels) -> (TaggedValue, TaggedValue) {
    (
        s.pair(heap, "LinkTable.entries: x, through its record and cell"),
        s.vector(heap, "LinkTable.namespace: y, bound only there"),
    )
}

/// Load `code` as a unit of its own, through `load_unit`, which gives it an
/// id that resolves and links its table, over `names`, in a fresh namespace
/// that binds `x`, and `y`, which the table does not name. Answers the id
/// and the descriptor. The namespace's `Rc` is dropped here, so only the
/// table holds it, and nothing roots the descriptor: each test puts it
/// where the edge it tests runs from.
fn load_linked(
    state: &mut VmState,
    mut code: CodeObject,
    names: &[&str],
    x: TaggedValue,
    y: TaggedValue,
) -> (CodeObjectId, TaggedValue) {
    code.links = Rc::new(LinkTable::new(
        names.iter().map(|&name| Rc::from(name)).collect(),
    ));
    let ns = Rc::new(Environment::with_heap(&state.heap));
    ns.define(&state.heap, "x", x);
    ns.define(&state.heap, "y", y);
    let literals = patina_core::LiteralPool::new(&state.heap.borrow());
    let unit = state.load_unit(code, Vec::new(), &ns, literals);
    let id = unit.id();
    let (desc, _window) = unit.into_parts();
    drop(ns);
    (id, desc)
}

/// The head of a full continuation with no extent, delivering into
/// `deliver_reg`.
fn full_head(deliver_reg: u16) -> VmContinuation {
    VmContinuation {
        dynamic_winds: Extent::EMPTY,
        prompt_stack: Extent::EMPTY,
        exception_handlers: Extent::EMPTY,
        deliver_reg,
        exit_status: None,
        abort_landing: false,
        stack_reserve_open: false,
    }
}

/// The head of a delimited continuation with no extent, delivering into
/// `deliver_reg`.
fn delimited_head(deliver_reg: Option<u16>) -> VmDelimitedContinuation {
    VmDelimitedContinuation {
        dynamic_winds: Extent::EMPTY,
        deliver_reg,
        depth_at_capture: Depth::BASE,
        wind_depth_at_capture: 0,
        handler_depth_at_capture: 0,
        prompt_stack: Extent::EMPTY,
        exception_handlers: Extent::EMPTY,
    }
}

/// A full continuation whose one frame is `frame`, delivering into its r0.
fn full_capture_of(state: &mut VmState, frame: Frame) -> TaggedValue {
    let stack = stack_of(vec![TaggedValue::NULL], vec![frame]);
    state.alloc_vm_continuation(full_head(0), CaptureFrames::Copy(&stack))
}

/// A delimited continuation whose one frame is `frame`, the identity.
fn delimited_capture_of(state: &mut VmState, frame: Frame) -> TaggedValue {
    let stack = stack_of(vec![TaggedValue::NULL], vec![frame]);
    state.alloc_vm_delimited_continuation(delimited_head(None), CaptureFrames::Copy(&stack))
}

/// Every register of a continuation's copy of a stack, bottom frame first,
/// read in its words (#945), as [`registers_of`] reads a stack's.
fn copy_registers(copy: StackCopy<'_>) -> Vec<TaggedValue> {
    let cells: Vec<ValueSlot> = copy.words.iter().map(ValueSlot::new).collect();
    let mut windows: Vec<Vec<TaggedValue>> = Frames::of_copy(&cells, copy.base)
        .map(|f| {
            let window = f.register_base..f.register_base + f.num_regs as usize;
            copy.words.range(window).collect()
        })
        .collect();
    windows.reverse();
    windows.concat()
}

/// A machine state whose registers are `registers` and whose frames are
/// `frames`, with no extent. With no frame given, the registers are the
/// window of one frame of [`holder_code`]: every register lies in a frame's
/// window (#714), and the walk of the frames reports them through it
/// (#906).
fn running(registers: Vec<TaggedValue>, mut frames: Vec<Frame>) -> ExecutionState {
    if frames.is_empty() {
        frames.push(Frame {
            num_regs: registers.len() as u16,
            ..frame(&holder_code(), CallFrame::NO_CLOSURE)
        });
    }
    ExecutionState::from_parts(
        stack_of(registers, frames),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    )
}

/// Hand-built code that only holds a window: no instructions, no constants
/// and no maps, so its frame keeps every register; and a label for its id,
/// which names no loaded code, so its frame reports no unit's table.
fn holder_code() -> Rc<CodeObject> {
    Rc::new(CodeObject {
        body: CodeBody {
            id: CodeObjectId::label(),
            ..code_holding(Vec::new()).body.clone()
        },
        ..(*code_holding(Vec::new())).clone()
    })
}

/// (a) A unit whose only holder is a closure of it in a register: marking
/// the closure marks its descriptor, which traces the unit's table (#943).
/// The closure holds no environment, so only the table reaches `x` and
/// `y`.
#[test]
fn a_closure_keeps_its_units_link_table() {
    let mut state = VmState::on_a_fresh_heap();
    let mut s = Sentinels::new(&state.heap.borrow());
    let (x, y) = linked_values(&state.heap.borrow(), &mut s);
    let (_, desc) = load_linked(&mut state, super::tests::code(), &["x"], x, y);
    let closure = (state.heap.borrow()).alloc_vm_closure(desc, &[]);
    state.execution = running(vec![closure], Vec::new());

    collect(&state);
    s.assert_survived(&state.heap.borrow());
}

/// (b) A unit whose only holder is a frame running it: the frame's code
/// word, its descriptor, traces its table (#942, #943).
#[test]
fn a_frame_keeps_its_units_link_table() {
    let mut state = VmState::on_a_fresh_heap();
    let mut s = Sentinels::new(&state.heap.borrow());
    let (x, y) = linked_values(&state.heap.borrow(), &mut s);
    let unit = load_linked(&mut state, super::tests::code(), &["x"], x, y);
    let frame = frame_of(&state, unit);
    state.execution = running(vec![TaggedValue::NULL], vec![frame]);

    collect(&state);
    s.assert_survived(&state.heap.borrow());
}

/// (c) A unit whose only holder is a frame of a full continuation that a
/// register holds: the frame's code word is a word of the continuation's
/// payload, which the marker visits, and the descriptor traces the table
/// then (#945). Until 4e.5 the payload was traced by the weak-id round, and
/// until #943 a code id was a key of its own, which this test kept from
/// colliding with the continuation's id.
#[test]
fn a_full_continuations_frame_keeps_its_units_link_table() {
    let mut state = VmState::on_a_fresh_heap();
    let mut s = Sentinels::new(&state.heap.borrow());
    let (x, y) = linked_values(&state.heap.borrow(), &mut s);
    let unit = load_linked(&mut state, super::tests::code(), &["x"], x, y);
    let frame = frame_of(&state, unit);
    let continuation = full_capture_of(&mut state, frame);
    state.execution = running(vec![continuation], Vec::new());

    collect(&state);
    s.assert_survived(&state.heap.borrow());
}

/// (d) As (c), for a delimited continuation.
#[test]
fn a_delimited_continuations_frame_keeps_its_units_link_table() {
    let mut state = VmState::on_a_fresh_heap();
    let mut s = Sentinels::new(&state.heap.borrow());
    let (x, y) = linked_values(&state.heap.borrow(), &mut s);
    let unit = load_linked(&mut state, super::tests::code(), &["x"], x, y);
    let frame = frame_of(&state, unit);
    let continuation = delimited_capture_of(&mut state, frame);
    state.execution = running(vec![continuation], Vec::new());

    collect(&state);
    s.assert_survived(&state.heap.borrow());
}

/// (e) A unit that only the code store holds: the store traces nothing, so
/// a collection frees the unit's descriptor, and what only its table and
/// the namespace the table holds reach, and the code-release hook lets the
/// unit go (#943).
#[test]
fn the_code_store_keeps_no_units_link_table() {
    let mut state = VmState::on_a_fresh_heap();
    let (x, y) = {
        let heap = state.heap.borrow();
        let x = heap.alloc_pair(TaggedValue::fixnum(0), TaggedValue::NULL);
        let y = heap.alloc_vector(vec![TaggedValue::fixnum(1)]);
        (x, y)
    };
    let (id, _) = load_linked(&mut state, super::tests::code(), &["x"], x, y);

    collect(&state);
    let heap = state.heap.borrow();
    assert_freed(&heap, x, "x, which only the unit's table links");
    assert_freed(&heap, y, "y, bound only in the namespace the table holds");
    drop(heap);
    state.absorb_dead_code();
    assert!(state.code_object(id).is_err(), "the hook let the unit go");
    assert!(state.code_units.is_empty());
}

/// (f) A placeholder the unit's table links, which only the table reaches:
/// a namespace's placeholder store is never traced, so the placeholder
/// lives because the frame running the unit marks its descriptor, whose
/// table's entry marks it, and the sweep's pass keeps it. A dropped one
/// would give its record and its cell back from the heap's counts.
#[test]
fn a_frame_keeps_a_placeholder_its_units_table_links() {
    let mut state = VmState::on_a_fresh_heap();
    let mut s = Sentinels::new(&state.heap.borrow());
    let (x, y) = linked_values(&state.heap.borrow(), &mut s);
    let unit = load_linked(&mut state, super::tests::code(), &["x", "later"], x, y);
    let frame = frame_of(&state, unit);
    state.execution = running(vec![TaggedValue::NULL], vec![frame]);
    let counts = |state: &VmState| {
        let heap = state.heap.borrow();
        (heap.binding_records(), heap.cells())
    };
    let before = counts(&state);

    collect(&state);
    s.assert_survived(&state.heap.borrow());
    assert_eq!(
        counts(&state),
        before,
        "later's placeholder, its record and cell"
    );
}

/// (g) A unit whose only holder is the running code (`RunningCode`): its
/// descriptor set, as the dispatch loop sets it when its cache changes,
/// with no frame and no closure of it.
#[test]
fn the_running_code_keeps_its_units_link_table() {
    let mut state = VmState::on_a_fresh_heap();
    let mut s = Sentinels::new(&state.heap.borrow());
    let (x, y) = linked_values(&state.heap.borrow(), &mut s);
    let (_, desc) = load_linked(&mut state, super::tests::code(), &["x"], x, y);
    state.execution.set_running(desc);

    collect(&state);
    s.assert_survived(&state.heap.borrow());
}

// ----------------------------------------------------------------------------
// The running code, through a run (#836)
// ----------------------------------------------------------------------------

/// Hand-assembled code with these instructions and constants, one
/// register and no global operand.
fn assembled(instructions: Vec<Instruction>, constants: Vec<TaggedValue>) -> CodeObject {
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
        constants,
    }
}

/// A machine that collects at every outermost poll (`GcMode::Zeal`), with a
/// unit A that answers 42, whatever its arguments, and a closure of A, which escapes A as
/// `MakeClosure` does, so that A stays loaded while the closure lives.
fn zeal_with_callee() -> (VmState, TaggedValue) {
    let heap = patina_core::heap::new_shared_heap();
    let globals = Rc::new(Environment::with_heap(&heap));
    let mut state = VmState::with_gc_mode(heap, globals, GcMode::Zeal);
    let globals = Rc::clone(state.global_env());
    let literals = patina_core::LiteralPool::new(&state.heap.borrow());
    let mut answer = assembled(
        vec![
            Instruction::LoadImmediate {
                dst: 0,
                val: TaggedValue::fixnum(42),
            },
            Instruction::Return { val: 0 },
        ],
        Vec::new(),
    );
    answer.body.arity = Arity::Variadic(0);
    let (a, window) = state
        .load_unit(answer, Vec::new(), &globals, literals)
        .into_parts();
    let closure = (state.heap.borrow()).alloc_vm_closure(a, &[]);
    state.code_ref(a).expect("loaded").escaped.set();
    // Unlike `eval_closure`, which keeps the unit's window open to the
    // `CALLEE` write, this closes it here, over a closure nothing roots yet:
    // nothing polls before each test puts the closure in B's constants,
    // which B's descriptor traces (#942).
    drop(window);
    (state, closure)
}

/// A closure of code no frame runs over a free variable that only it
/// reaches, a vector; and the vector. A frame given the closure holds the
/// vector until a tail call replaces the frame's closure (`tail_replace`),
/// so a collection that frees it came after the replacement: the witness
/// that a test's collection lands in the window it names. Its free
/// variables are traced as any closure's, and its descriptor is of a unit
/// of its own, a copy of a body this machine did not load
/// (`absorb_dead_code` drops it and changes nothing), so the frame's own
/// code word is all that keeps the frame's unit.
fn doomed_frame_closure(state: &VmState) -> (TaggedValue, TaggedValue) {
    let heap = state.heap.borrow();
    let doomed = heap.alloc_vector(vec![TaggedValue::fixnum(7)]);
    let empty = code_holding(Vec::new());
    let code = Rc::new(CodeObject {
        body: CodeBody {
            num_free: 1,
            ..empty.body.clone()
        },
        ..(*empty).clone()
    });
    let desc = describe(&heap, &code);
    let closure = heap.alloc_vm_closure(desc, &[doomed]);
    (closure, doomed)
}

/// Code that tail-calls the closure in its first constant: `outside` the
/// dispatch loop, with more arguments than it stages, or in it.
fn tail_calling(closure: TaggedValue, outside: bool) -> CodeObject {
    let args = vec![
        0;
        if outside {
            super::running::STAGED + 1
        } else {
            0
        }
    ];
    assembled(
        vec![
            Instruction::LoadConst { dst: 0, idx: 0 },
            Instruction::TailCall { func: 0, args },
        ],
        vec![closure],
    )
}

/// A call polls once: at the entry of the closure it calls, or on its return
/// where what it calls has no entry, as a parameter has none. Under zeal the run collects there and at the loop's
/// start, and nowhere else.
#[test]
fn a_call_polls_once_whatever_it_calls() {
    for parameter in [false, true] {
        let (mut state, mut callee) = zeal_with_callee();
        if parameter {
            callee = (state.heap.borrow()).alloc_parameter(TaggedValue::fixnum(42), None);
        }
        let caller = super::tests::load_in_globals(
            &mut state,
            assembled(
                vec![
                    Instruction::LoadConst { dst: 0, idx: 0 },
                    Instruction::Call {
                        func: 0,
                        args: Vec::new(),
                        dst: 0,
                    },
                    Instruction::Return { val: 0 },
                ],
                vec![callee],
            ),
            Vec::new(),
        );
        let collections = state.heap.borrow().gc_collections();

        #[expect(
            clippy::disallowed_methods,
            reason = "[test] a driver entry, so its polls collect; the test holds the callee in \
                      the caller's constants, which a root reaches"
        )]
        let result = execute(&mut state, caller);
        assert_eq!(result.ok(), Some(TaggedValue::fixnum(42)));
        assert_eq!(
            state.heap.borrow().gc_collections() - collections,
            2,
            "at the loop's start and at the call, of a parameter: {parameter}"
        );
    }
}

/// What the tests below find at the callee's entry poll, after a tail call
/// that took its frame from the unit whose table links `x`. Made outside the
/// loop, the call is an instruction of that unit's code still, and borrows it,
/// so the running code's descriptor keeps the unit. Made in the loop, nothing
/// has it: the poll is the callee's own, and the unit is garbage there.
fn assert_kept_only_outside(heap: &Heap, s: &Sentinels, x: TaggedValue, outside: bool) {
    if outside {
        s.assert_survived(heap);
    } else {
        assert_freed(heap, x, "x, which the unit that made the call linked");
    }
}

/// A top-level form that ends in a tail call: the loop starts with the
/// form's unit B as its running code, and the callee's entry poll comes
/// after the call has given B's frame to the callee. Outside the loop B is
/// then held only by the code store and by the running code's descriptor
/// (`RunningCode`), which keeps its table. Under zeal the run collects at the
/// loop's start and at that entry poll, and nowhere else: the callee's
/// `Return` passes none. B's frame runs under a retired closure whose free
/// variable alone holds a doomed vector: freed, it shows the second
/// collection came after the tail call, while B's frame no longer held B.
#[test]
fn a_tail_call_from_a_top_level_form_keeps_the_forms_link_table() {
    for outside in [true, false] {
        let (mut state, closure) = zeal_with_callee();
        let mut s = Sentinels::new(&state.heap.borrow());
        let (x, y) = linked_values(&state.heap.borrow(), &mut s);
        let (_, b) = load_linked(&mut state, tail_calling(closure, outside), &["x"], x, y);
        let (retired, doomed) = doomed_frame_closure(&state);
        let b = state.code_ref(b).expect("loaded");
        state.execution.push_frame(b, retired, 0).unwrap();
        let collections = state.heap.borrow().gc_collections();

        let result = super::run_top_frame(&mut state);
        assert_eq!(result.ok(), Some(TaggedValue::fixnum(42)));
        assert_eq!(
            state.heap.borrow().gc_collections() - collections,
            2,
            "at the loop's start and at the callee's entry, after the tail call"
        );
        let heap = state.heap.borrow();
        assert_kept_only_outside(&heap, &s, x, outside);
        assert_freed(
            &heap,
            doomed,
            "doomed: B's frame's closure, replaced by the tail call",
        );
    }
}

/// The same after a return: a frame of unit M is below the form's unit B,
/// whose `Return` lands in M with no poll, and M tail-calls A. At A's entry
/// poll M is held only by the code store and the running code's descriptor,
/// which is M's, not B's, that the loop started with. The run collects twice,
/// at the loop's start, when M's frame keeps its table, and at A's entry. M's
/// frame runs under a retired closure whose free variable alone holds a
/// doomed vector, freed only by a collection after M's tail call replaced
/// the closure (as in the test above).
#[test]
fn a_tail_call_after_a_return_keeps_the_callers_link_table() {
    for outside in [true, false] {
        let (mut state, closure) = zeal_with_callee();
        let mut s = Sentinels::new(&state.heap.borrow());
        let (x, y) = linked_values(&state.heap.borrow(), &mut s);
        let (_, m) = load_linked(&mut state, tail_calling(closure, outside), &["x"], x, y);
        let (retired, doomed) = doomed_frame_closure(&state);
        let m = state.code_ref(m).expect("loaded");
        state.execution.push_frame(m, retired, 0).unwrap();
        let b = super::tests::load_in_globals(
            &mut state,
            assembled(
                vec![
                    Instruction::LoadImmediate {
                        dst: 0,
                        val: TaggedValue::fixnum(1),
                    },
                    Instruction::Return { val: 0 },
                ],
                Vec::new(),
            ),
            Vec::new(),
        );
        let collections = state.heap.borrow().gc_collections();

        #[expect(
            clippy::disallowed_methods,
            reason = "[test] a driver entry, so its polls collect; the test holds the closure in M's \
                  constants, which a root reaches, and the sentinels and the doomed vector, which \
                  it checks against the free lists"
        )]
        let result = execute(&mut state, b);
        assert_eq!(result.ok(), Some(TaggedValue::fixnum(42)));
        assert_eq!(
            state.heap.borrow().gc_collections() - collections,
            2,
            "at the loop's start and at A's entry, after M's tail call"
        );
        let heap = state.heap.borrow();
        assert_kept_only_outside(&heap, &s, x, outside);
        assert_freed(
            &heap,
            doomed,
            "doomed: M's frame's closure, replaced by the tail call",
        );
    }
}

/// A nested loop puts back the running code of the loop it runs in when it
/// returns, so that the outer loop's next poll still sees its own: here a
/// unit B is the running code, a nested loop runs unit C to its return,
/// and B's table is kept by a collection after it.
#[test]
fn a_nested_loop_puts_back_the_running_code_when_it_returns() {
    let mut state = VmState::on_a_fresh_heap();
    let mut s = Sentinels::new(&state.heap.borrow());
    let (x, y) = linked_values(&state.heap.borrow(), &mut s);
    let (_, b) = load_linked(&mut state, super::tests::code(), &["x"], x, y);
    state.execution.set_running(b);
    // `.id()` here, not at the use: a `LoadedUnit` shadowed below would
    // keep its window open to the end of the test, through the nested loop.
    let c = super::tests::load_in_globals(&mut state, super::tests::code(), Vec::new())
        .into_parts()
        .0;
    let c = state.code_ref(c).expect("loaded");
    state
        .execution
        .push_frame(c, CallFrame::NO_CLOSURE, 0)
        .unwrap();

    #[expect(
        clippy::disallowed_methods,
        reason = "[test] a nested loop, under its `NoGcScope`, which collects nothing: the \
                  sentinels the test holds across it and reads back after stay where they are"
    )]
    let exit = run_loop_until_outcome(&mut state, Depth::BASE, LoopDriver::Nested);
    assert!(matches!(exit, Ok(LoopExit::Returned(_))));
    assert_eq!(state.execution.running(), b, "B's descriptor, put back");

    collect(&state);
    s.assert_survived(&state.heap.borrow());
}

/// The same when the nested loop ends in an error no handler takes: unit
/// C tail-calls the empty list.
#[test]
fn a_nested_loop_puts_back_the_running_code_when_it_fails() {
    let mut state = VmState::on_a_fresh_heap();
    let mut s = Sentinels::new(&state.heap.borrow());
    let (x, y) = linked_values(&state.heap.borrow(), &mut s);
    let (_, b) = load_linked(&mut state, super::tests::code(), &["x"], x, y);
    state.execution.set_running(b);
    // `.id()` at the binding, as in the test above.
    let c = super::tests::load_in_globals(
        &mut state,
        tail_calling(TaggedValue::NULL, false),
        Vec::new(),
    )
    .into_parts()
    .0;
    let c = state.code_ref(c).expect("loaded");
    state
        .execution
        .push_frame(c, CallFrame::NO_CLOSURE, 0)
        .unwrap();

    #[expect(
        clippy::disallowed_methods,
        reason = "[test] a nested loop, under its `NoGcScope`, which collects nothing: the \
                  sentinels the test holds across it and reads back after stay where they are"
    )]
    let exit = run_loop_until_outcome(&mut state, Depth::BASE, LoopDriver::Nested);
    assert!(exit.is_err(), "a call of the empty list, with no handler");
    assert_eq!(state.execution.running(), b, "B's descriptor, put back");

    collect(&state);
    s.assert_survived(&state.heap.borrow());
}

/// An outermost loop, the driver's, which may collect, saves no running
/// code across its run (#942): no loop runs around it, and a descriptor
/// saved in a Rust local there would be no root. It puts back `#f`, and
/// leaves no descriptor of its own form, which the form's release lets go,
/// in the slot.
#[test]
fn an_outermost_loop_puts_back_no_running_code() {
    let mut state = VmState::on_a_fresh_heap();
    let (stale, _) =
        super::tests::load_in_globals(&mut state, super::tests::code(), Vec::new()).into_parts();
    state.execution.set_running(stale);
    let unit = super::tests::load_in_globals(&mut state, super::tests::code(), Vec::new());
    #[expect(
        clippy::disallowed_methods,
        reason = "[test] the test's driver entry, outermost; the test holds no heap value across \
                  it but the word it reads back, which it compares and never reads through"
    )]
    let result = execute(&mut state, unit);
    assert!(result.is_ok());
    assert_eq!(state.execution.running(), TaggedValue::FALSE);
}

/// Where an escape lands: unit W, the loop's running code, tail-calls a full
/// continuation whose one frame runs unit U, and whose ref only W's register
/// holds. The continuation lands in U's frame, in place of W's frame and
/// registers, and U tail-calls A. At A's entry poll U is held only by the
/// code store and the running code's descriptor (the continuation's ref went
/// with W's registers, and its store entry with the landing's collection),
/// which is U's: W's, the loop's start's, would not keep it. Under zeal the
/// run collects at the loop's start, where the escape lands, and at A's
/// entry.
#[test]
fn a_tail_call_where_an_escape_lands_keeps_the_landing_units_link_table() {
    for outside in [true, false] {
        let (mut state, closure) = zeal_with_callee();
        let mut s = Sentinels::new(&state.heap.borrow());
        let (x, y) = linked_values(&state.heap.borrow(), &mut s);
        let unit = load_linked(&mut state, tail_calling(closure, outside), &["x"], x, y);
        let k = {
            let frame = frame_of(&state, unit);
            full_capture_of(&mut state, frame)
        };
        // `.id()` at the binding: a shadowed `LoadedUnit` would keep its window
        // open through the run.
        let mut w = assembled(
            vec![Instruction::TailCall {
                func: 0,
                args: Vec::new(),
            }],
            Vec::new(),
        );
        // The register that `k` is put in is written before the code starts.
        w.body.arity = Arity::Fixed(1);
        let w = super::tests::load_in_globals(&mut state, w, Vec::new())
            .into_parts()
            .0;
        let w = state.code_ref(w).expect("loaded");
        let base = state
            .execution
            .push_frame(w, CallFrame::NO_CLOSURE, 0)
            .unwrap();
        state.execution.set_top(base, 0, k);
        let collections = state.heap.borrow().gc_collections();

        let result = super::run_top_frame(&mut state);
        assert_eq!(result.ok(), Some(TaggedValue::fixnum(42)));
        assert_eq!(
            state.heap.borrow().gc_collections() - collections,
            3,
            "at the loop's start, where the escape lands, and at A's entry"
        );
        assert_freed(
            &state.heap.borrow(),
            k,
            "the continuation, which went with W's registers",
        );
        assert_kept_only_outside(&state.heap.borrow(), &s, x, outside);
    }
}
