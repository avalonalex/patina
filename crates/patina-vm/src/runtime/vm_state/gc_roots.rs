//! GC root providers for the VM (`docs/GC_DESIGN.md` §5.2).
//!
//! Unlike the tree-walker, whose live state is a Rust local, the VM keeps
//! everything on `VmState` — so `unsafe impl RootProvider<CoreModel> for
//! VmState` covers almost the whole root set. The provider trait is
//! patina-gc's unsafe trait since 5a.3 (#1053), whose `# Safety` clauses
//! the impl's `SAFETY` comment answers; the machine lends it to each
//! collection at its safe points, never registers it.
//!
//! A captured continuation is no part of it since 4e.5 (#945): it is a heap
//! object whose payload is words (`types::continuation`), traced by the
//! marker as a vector is, from whatever holds the object, and charged as
//! heap bytes when it is made. Until then the payloads lived in two **weak**
//! side tables on `VmState`, reached through handles charged their size
//! (#606), which this impl traced only for the handles marking had reached
//! (`trace_weak_ids`) and pruned of the rest after marking (`sweep_weak`);
//! tracing them as strong roots had made every capture immortal. That
//! protocol was sound only because every touch of the tables stayed within
//! one dispatch and nested loops deferred.
//!
//! A frame's closure was another member, a bare index (`ObjectIndex`) that
//! a pass over every `TaggedValue` would have stepped past, rooted through a
//! visitor method of its own. It is a value like the frame's registers now
//! (#682).
//!
//! Another was each unit's link table (#836), which the code store never
//! traces: until 4e.3 marking queued the code id each descriptor, frame and
//! closure reported, and this impl traced the table of the unit each one
//! named, in a fixpoint round of its own. Since #943 a unit's descriptors
//! hold its table, and the marker traces it from them, once a collection:
//! a unit's code, its constants and its
//! table live while any of its descriptors is marked.
//!
//! The registers and the frames' closures and code words are reported as
//! slots, where they live (#682, #942): words of the register stack (#908).
//! The code's constants are its descriptor's, which marking traces. The
//! live extents' records are pinned, and so are the scratch arguments and
//! the pending escape, empty or unset at every safe point.
//!
//! The live register stack is the one part of the state its derived trace
//! leaves out: [`trace_frames`] walks the frames instead, reports each
//! frame's closure and the registers its map keeps, and its code word
//! unless the frame above left the same word (#983), and clears the
//! rest, in one pass (#906). A capture clears its copy by the same walk
//! ([`retire_snapshot`]), before its object is made, and the object's trace
//! then visits its every word: the headers' other words are fixnums, which
//! the marker passes over.
//!
//! Rust-stack temporaries (`mem::take`n buffers, primitive argument
//! vectors, a capture's extents until its object holds them) are handled by
//! deferral or by an `AssertNoGc` rather than tracing — see `NoGcScope` and
//! §7. The environments a library's load set aside were too, until they
//! moved onto a traced stack (#677), which went when the load stopped
//! swapping the machine's globals (#823).

use patina_core::heap::Heap;
use patina_core::{CoreModel, DynSlotVisitor, GC_CHECK, RootPass, RootProvider, Trace};

use crate::types::frame_stack::{Buffer, Frames};
use crate::types::{CallFrame, CodeBody, CodeRef, FrameStack, Reg};
use patina_core::{TaggedValue, ValueSlot};

use super::VmState;

/// What retirement writes into a register its frame's map calls dead. In a
/// check build (`GC_CHECK`: debug, or release with `gc-check`) that is
/// `DEAD_SLOT`, which the VM refuses to read (`VmState::reg_at`,
/// `control::argument_reg`) and the heap refuses to store, so a map that
/// calls a live register dead panics at the read rather than handing the
/// program a legal `UNSPECIFIED` (#625, GC_PRD §11.1 invariant 3). A plain
/// release build writes `UNSPECIFIED`.
const RETIRED: TaggedValue = if GC_CHECK {
    TaggedValue::DEAD_SLOT
} else {
    TaggedValue::UNSPECIFIED
};

/// A collection's walk of the live frames (#906, GC_PRD §11.1 invariant 3):
/// in one pass, each frame's code word, its descriptor (#942), and its
/// closure are reported where they live (the code word once for a run of
/// frames that share it, as the visit left it, #983), each of its
/// registers that the map at its pc keeps is reported where it lives, a run
/// at a time, and every other register of its window is overwritten with
/// [`RETIRED`]. This is the register stack's whole trace:
/// `ExecutionState`'s derived trace skips the field for it, and
/// `VmState`'s `trace_roots` calls it. Until #906 a pass of its own retired
/// the registers before each collection, and the derived trace then
/// reported the file whole; until #908 the frames were a vector of their
/// own, whose derived trace reported their closures and code.
///
/// **Clearing, not skipping.** A register the walk does not report holds no
/// reference once it returns, so nothing that reads the register stack
/// afterwards, a capture's copy or the step tracer or the reader a wrong map
/// leaves, finds a pointer to an object this collection freed: a wrong map
/// retains garbage or panics at the read of a `DEAD_SLOT` (#625), and never
/// exposes a freed referent. The writes go through `&self`: a register is a
/// `Cell`, the slot the visitor is shown (#682).
///
/// It runs only inside a collection, so only where one may run: with the
/// driver, at depth 0 (#702). A nested loop with no driver collects nothing,
/// and so clears nothing: the frames beneath it are suspended in the middle
/// of an instruction, which may read its operands again when it resumes.
/// The one nested loop that may collect, a load stub's lent load (#948),
/// has beneath it the load stub's frame, suspended in the middle of its
/// `LoadLibraryAtCall` at a pc whose map keeps every register (as every
/// stub's does), and beneath that frames at their calls' return pcs, which
/// their maps cover as at any collection; between them, the lent loops of
/// nested loads, each with its stub frame the same.
///
/// What [`scan_frames`] does at each frame holds here: hand-built code
/// keeps every register, and a frame at an unmapped pc panics in a check
/// build and keeps every register in a plain release one. No word lies
/// outside every frame (#714): a frame is its header and its window, and
/// the walk goes from one to the next by the distance the header records,
/// which a debug build checks against the buffer first
/// (`FrameStack::assert_frames_tile`).
///
/// Each frame's maps are its code's, read from the descriptor its code word
/// names in the heap being marked (#943, as #942's spike did), which the
/// visitor lends through its typed `heap()` (`SlotVisitor<CoreModel>`, whose
/// model's `Heap` is core's, Q1 (d) on #1053): a visitor with no heap, which
/// marks nothing, has every register reported.
///
/// The census reads the stack's shape here, as the collection starts.
pub(in crate::runtime) fn trace_frames<B: Buffer>(
    stack: &FrameStack<B>,
    visitor: &mut DynSlotVisitor<'_>,
) {
    let (frames, registers) = stack.census_shape();
    patina_core::census::stack_shape(frames, registers);
    if cfg!(debug_assertions) {
        stack.assert_frames_tile();
    }
    let words = stack.words();
    // The heap being marked, whose descriptors hold the frames' maps, as a
    // raw pointer: a reference would hold `visitor` borrowed across the
    // reports below (E0502).
    let heap: Option<*const Heap> = visitor.heap().map(std::ptr::from_ref);
    let resolve = |desc: TaggedValue| {
        // SAFETY: `SlotVisitor<CoreModel>`'s third safety clause
        // (`patina_gc::SlotVisitor`): the heap a visitor's `heap()` answers
        // stays alive, and is not mutably borrowed, across all of that
        // visitor's reports, and its objects are the ones the reported
        // words name. This pointer is read only within this call, while
        // `visitor` is lent to it, between its reports. Releasing code needs
        // `&mut Heap`, which the clause rules out, so no code is released
        // during the walk, and the body `scan_frames` caches (`last_body`)
        // stays the one its frame's word names across the later reports.
        let heap = unsafe { &*heap? };
        // SAFETY: a frame's code word on the live stack: a live descriptor,
        // which the frame roots, and whose unit the frame keeps in use, so
        // not released (`CodeRef::of_word`). Read through the base
        // the heap keeps, since the collection has the region out.
        unsafe { CodeRef::of_word(heap, desc) }.map(CodeRef::body_ptr)
    };
    // The code word the last report left, as the visitor left it (#983).
    let mut shown: Option<TaggedValue> = None;
    scan_frames(words, stack.frames(), resolve, |scanned| match scanned {
        Scanned::Frame(frame) => {
            let base = frame.register_base;
            // The code word, three below the frame's first register, reported
            // unless it is the word the frame above's report left (#983). A
            // recursion's frames share one: a million of them cost a visit
            // each at every collection, and every visit after the first
            // marked nothing (`deep-descent`, +2.1% in instructions from
            // 4e.2). Skipping them is sound because marking a word twice does
            // nothing more, and a check build's word carries its generation,
            // so a skipped word is the same bits as the one checked. The word
            // is compared as the visit left it, so a visitor that rewrites
            // the slot while it visits it is shown every frame's word. One
            // that leaves the word and records the slot, to update it after
            // moving the object, is not: it sees the run's first word only,
            // which is sound only because descriptors never move in any
            // planned collector (the non-moving space, PRD/GC_PRD.md §7). A
            // collector that moves them reports every frame's word again.
            // Each report goes through `ValueSlot`'s `Trace`, which lends
            // the slot itself (5a.12a, #1053), a run in one report.
            let code = &words[base - 3];
            if shown != Some(code.get()) {
                code.trace(visitor);
                shown = Some(code.get());
            }
            // The closure, the word below the frame's first register.
            words[base - 1..base].trace(visitor);
        }
        Scanned::Live(run) => run.trace(visitor),
    });
    // The stack's copy of the top frame's code word, which the dispatch
    // loop compares, taken from the word the visitor was shown.
    stack.reload_top_code();
}

/// A capture's pass over its copy (#906, GC_PRD §13): the walk a collection
/// makes of the live frames ([`trace_frames`]), over the copy's frames and
/// with nothing to report, so that each register its frame's map calls dead
/// is overwritten with [`RETIRED`] in the copy; and with it `hole`, the
/// register of the copy's top frame that invoking the continuation delivers
/// into, with `UNSPECIFIED`, as a register that waits for a value holds
/// (`ExecutionState::await_destination`). `words` and `base` are the copy in the payload the capture is
/// writing, before its object is made (#945); the object's trace then
/// visits its every word, so no continuation carries a pointer nothing
/// traces.
///
/// **The hole.** The capturing call never returns a value into it, and an
/// arrival writes it before the frame runs again (`step_wind_jump`,
/// `append_delimited`), so it is dead by construction, though the frame's
/// map names it: a call's destination is live from the call on. Whatever
/// it still holds would be retained for the continuation's whole life, and
/// chains: `guard`'s expansion is `((call/cc …))`, so the register holds the
/// thunk the previous `guard` delivered, which closes over its own
/// continuation, whose snapshot holds the one before. A loop catching one
/// raise an iteration retained nine heap objects an iteration for the life
/// of its frame (296 MB at 160k). [`CallFrame::NO_RETURN`] is the hole of a
/// capture made as a primitive's callback, which is in no window (#714),
/// and there is nothing to clear.
///
/// **The escaped bit** (#943, `PRD/GC_PRD.md` §9.7). The walk visits every
/// frame of the copy, and so sets the escaped bit of each one's unit, where
/// it reads the frame's body ([`resolve_escaping`]), once for each run of
/// frames in the same code: a unit whose frame a continuation holds may run
/// again after its form has finished, so the form's end must not release
/// it, and it lives while the continuation marks its descriptor.
///
/// **The hole first.** Its write comes before the walk, which reads no
/// register but in a check build, so the order changes nothing in the
/// copy. Written after, the hole stayed live across the walk, and with the
/// bit's store in the loop the walk spilt it and made its constants again
/// at every frame, about 3,500 instructions per capture of a 1,000-frame
/// stack: the capture targets' 1,000-frame probes, +2.1 to +2.6% over the
/// basis, read +0.2 to +1.2% with the hole first and the store out of line
/// (instruction counts, 2026-11-30, #943).
///
/// Out of line and cold, as the pass it replaces was, so that the capture
/// paths keep their shape. Cold changes no caller's code; it places the
/// function among the binary's last, where its address follows the size of
/// everything linked before it, core's collector included, and a capture
/// of a deep stack spends most of its time in the walk's inner loop. Where
/// that loop crosses a 4 KiB boundary the VM's capture probes cost 14 to
/// 21% more cycles at equal instructions, as 192 bytes more of core made
/// it do in the build with functions aligned to 64 bytes (GC stage 5a.3,
/// PR 5); in the shipped build it then sat about 1.8 KiB short of one.
/// Not cold costs more: among the VM's functions, its 612 bytes move every
/// function after it, and `reenter1000`, whose own code did not move, fell
/// into a mode 32% slower in most runs of either build.
///
/// **On macOS, a section of its own** (#1105), which the `patina` binary
/// aligns to a page (`crates/patina-repl/build.rs`): the loop's offset in
/// its page is then fixed, whatever is linked before it, and the capture
/// probes ran 9 to 13% fewer cycles than with the loop across a boundary
/// (2026-12-20, against 39328b51). Other binaries and Linux keep the
/// function cold, wherever it falls.
// SAFETY: the section holds this function's code only, in the executable
// `__TEXT` segment, with the attributes the linker gives code; no symbol
// in it collides with another, and nothing reads it as data.
#[cfg_attr(
    target_os = "macos",
    unsafe(link_section = "__TEXT,__retire,regular,pure_instructions")
)]
#[cold]
#[inline(never)]
pub(in crate::runtime) fn retire_snapshot(
    words: &[ValueSlot],
    base: usize,
    hole: Option<Reg>,
    heap: &Heap,
) {
    if base != 0
        && let Some(hole) = hole
        && hole != CallFrame::NO_RETURN
    {
        words[base + hole as usize].set(TaggedValue::UNSPECIFIED);
    }
    scan_frames(
        words,
        Frames::of_copy(words, base),
        |desc| resolve_escaping(heap, desc),
        |_scanned| {
            // The copy returns through the interpreter (#1432): its frames may
            // come back above others than those they were called by.
            #[cfg(feature = "jit")]
            if let Scanned::Frame(frame) = _scanned {
                crate::types::frame_stack::forget_compiled_return(words, frame.register_base);
            }
        },
    );
}

/// A capture's resolution of a copied frame's code word: its body, as
/// [`trace_frames`] reads it, with its unit's escaped bit set (#943). Out
/// of line, so that the walk's loop, which calls it only where the code
/// word changes, keeps no register for the store.
#[inline(never)]
fn resolve_escaping(heap: &Heap, desc: TaggedValue) -> Option<*const CodeBody> {
    // SAFETY: a copied frame's code word, which the copy's frames name as
    // the live stack's did: a live descriptor whose unit the frame keeps in
    // use, so not released while the capture walks it.
    let code = unsafe { CodeRef::of_word(heap, desc) }?;
    code.escaped.set();
    Some(code.body_ptr())
}

/// What [`scan_frames`] hands its caller: a frame, as the walk comes to
/// it, and then each run of that frame's registers its map keeps.
enum Scanned<'a> {
    Frame(&'a CallFrame<'a>),
    Live(&'a [ValueSlot]),
}

/// The walk [`trace_frames`] and [`retire_snapshot`] share: for each frame
/// of `frames`, over `words`, top first, hand `each` the frame, then the registers of its
/// window that the map at its pc keeps, a run at a time, and overwrite the
/// rest with [`RETIRED`] ([`scan_window`]). `resolve` reads a frame's body
/// from its code word, once for each run of frames in the same code.
///
/// - **A code word `resolve` reads no body from** keeps every register.
/// - **Hand-built code** has no maps, and keeps every register.
/// - **A frame at a pc its code has no map for,** one no frame can be
///   suspended at (#905, GC_PRD §11.1 invariants 2 and 5), means the
///   compiler missed a suspension point: a check build panics there
///   ([`unmapped_pc`]), and a plain release build keeps every register of
///   the frame.
///
/// A frame is taken apart by name, so that a new field has to be placed.
///
/// Its loop's code is measured: [`retire_snapshot`]'s "the hole first"
/// note records a spill a register more in the loop cost the capture
/// targets 1.4 to 2.1 points, which only the targets run would catch, so an
/// edit here is checked by it.
#[inline(always)]
fn scan_frames(
    words: &[ValueSlot],
    frames: Frames<'_>,
    mut resolve: impl FnMut(TaggedValue) -> Option<*const CodeBody>,
    mut each: impl FnMut(Scanned<'_>),
) {
    // The code word last resolved and its body: neighbouring frames mostly
    // run the same code, as a recursion's do, and the heap does not change
    // during the walk. `u64::MAX` is no code word (a descriptor is an
    // object), and a null body is a word that resolved to nothing.
    let mut last_raw: u64 = u64::MAX;
    let mut last_body: *const CodeBody = std::ptr::null();
    for frame in frames {
        each(Scanned::Frame(&frame));
        let CallFrame {
            pc,
            register_base,
            num_regs,
            // The frame's closure, a word of the stack: the caller's to
            // report for the live stack, and a snapshot's own trace's.
            closure: _,
            // A register number, in the caller's window.
            return_reg: _,
            // The frame's code word, a word of the stack: the caller's to
            // report for the live stack, and a snapshot's own trace's; read
            // here for the frame's body.
            desc,
            // No value: the view's lifetime.
            _stack: _,
        } = frame;
        let window = &words[register_base..register_base + num_regs as usize];
        if desc.raw() != last_raw {
            last_raw = desc.raw();
            last_body = resolve(desc).unwrap_or(std::ptr::null());
        }
        if last_body.is_null() {
            each(Scanned::Live(window));
            continue;
        }
        // SAFETY: the descriptor is a frame's word and lives, and its entry
        // holds the body (`CodeRef`'s comment).
        let code: &CodeBody = unsafe { &*last_body };
        // Hand-built code has no maps, and keeps every register.
        let Some(maps) = &code.register_roots else {
            each(Scanned::Live(window));
            continue;
        };
        let Some(roots) = maps.at(pc) else {
            if GC_CHECK {
                unmapped_pc(&frame, code);
            }
            each(Scanned::Live(window));
            continue;
        };
        // A map of nothing but ones keeps every register, written or not: a
        // stub's, and the one a unit of too many maps falls back to.
        let keeps_all = GC_CHECK && roots.iter().all(|&word| word == u64::MAX);
        scan_window(
            window,
            roots,
            switches::dropped(roots, num_regs),
            &mut |run| {
                if GC_CHECK && !keeps_all {
                    assert_no_dead_slot(window, run, pc, code);
                }
                each(Scanned::Live(run))
            },
        );
    }
}

/// One window against `roots`, the map of its frame's pc: hand `live` each
/// run of registers the map keeps, and overwrite every other register with
/// [`RETIRED`]. Register `r` is bit `r % 64` of word `r / 64`, and a
/// register past the map's words is dead. `dropped` is a register
/// a wrong-map control has the walk treat as dead although the map keeps it
/// (`test_support::DropHighestLive`, #625); `None` outside the controls.
#[inline(always)]
fn scan_window(
    window: &[ValueSlot],
    roots: &[u64],
    dropped: Option<usize>,
    live: &mut impl FnMut(&[ValueSlot]),
) {
    // Where the run of kept registers now open starts.
    let mut run = 0;
    for (word, registers) in window.chunks(64).enumerate() {
        let kept = roots.get(word).copied().unwrap_or(0);
        for (bit, register) in registers.iter().enumerate() {
            let reg = word * 64 + bit;
            if kept & (1 << bit) == 0 || dropped == Some(reg) {
                if run < reg {
                    live(&window[run..reg]);
                }
                register.set(RETIRED);
                run = reg + 1;
            }
        }
    }
    if run < window.len() {
        live(&window[run..]);
    }
}

/// A check build's refusal of a frame whose map at `pc` names a register of
/// `run` that holds `DEAD_SLOT`: one the frame never wrote, or that an earlier
/// map called dead (#1410). The frame would go on to read it, and in a plain
/// release build it holds whatever the window held before.
fn assert_no_dead_slot(window: &[ValueSlot], run: &[ValueSlot], pc: usize, code: &CodeBody) {
    if let Some(dead) = run.iter().find(|r| r.get() == TaggedValue::DEAD_SLOT) {
        let reg = window.iter().position(|slot| std::ptr::eq(slot, dead));
        let after = pc.checked_sub(1).and_then(|pc| code.instructions.get(pc));
        panic!(
            "the map of code {} ({:?}) at pc {pc}, after {after:?}, names r{}, \
             which holds DEAD_SLOT (#1410)",
            code.id,
            code.name,
            reg.expect("a run of the window's own slots"),
        )
    }
}

/// A check build's refusal of a frame found at a pc with no map (#905).
#[cold]
#[inline(never)]
fn unmapped_pc(frame: &CallFrame<'_>, code: &CodeBody) -> ! {
    let after = (frame.pc.checked_sub(1)).and_then(|pc| code.instructions.get(pc));
    panic!(
        "a frame of code {} ({:?}) is at pc {}, after {after:?}, which has no \
         register map: no frame can be suspended there (#905)",
        code.id, code.name, frame.pc
    )
}

/// The positive controls' switches, read here and at the ends of the load
/// windows (`push_top_frame`, `set_suspension`), each off unless
/// `test-support` is compiled in and a control turned it on
/// (`test_support`). Without the feature each is a constant, and the test
/// that reads it folds away.
#[cfg(not(feature = "test-support"))]
pub(in crate::runtime) mod switches {
    /// The register a wrong-map control drops from `roots` (#625,
    /// `test_support::DropHighestLive`): `None`, so the comparison in
    /// `scan_window` folds away.
    #[inline(always)]
    pub(in crate::runtime) fn dropped(_roots: &[u64], _num_regs: u16) -> Option<usize> {
        None
    }

    /// Whether the machine checks for an open window just before a loaded
    /// unit's frame is pushed (#836, `test_support::PollInWindow`): never.
    #[inline(always)]
    pub(in crate::runtime) fn poll_before_frame_push() -> bool {
        false
    }

    /// Whether it checks just before an `eval`'s closure is written into
    /// `CALLEE` (#836, `test_support::PollInWindow`): never.
    #[inline(always)]
    pub(in crate::runtime) fn poll_before_callee_write() -> bool {
        false
    }

    /// Whether a load stub's load keeps its copy of the primitive's state
    /// raw, unrooted (#948, `test_support::UnrootedLoadCopy`): never.
    #[inline(always)]
    pub(in crate::runtime) fn unrooted_load_copy() -> bool {
        false
    }

    /// Whether every return collects (#1205,
    /// `test_support::CollectAtReturns`): never.
    #[inline(always)]
    pub(in crate::runtime) fn collect_at_returns() -> bool {
        false
    }
}

#[cfg(feature = "test-support")]
pub(in crate::runtime) use crate::test_support as switches;

// SAFETY: it reports through its derived trace (#686), which names every
// field (`check_gc_trace_names.py` reads the hand-written traces it reaches)
// and reports each value they hold; then the register stack through
// `trace_frames`, which reports each frame's closure and live registers
// under its map, or every register when the visitor lends no heap, and each
// frame's code word as a slot, once for a run of frames that share it
// (#983): the later frames' slots hold the same word and are not shown,
// which is sound while no collector moves a code descriptor, none planned
// does, and the shown slot keeps the descriptor alive for all of them.
// It lends the visitor to those two only and keeps nothing of it. Its
// machine lends it at the machine's own safe point, where nothing holds it
// mutably, so it is always ready.
unsafe impl RootProvider<CoreModel> for VmState {
    /// `VmState`'s derived trace (#686), whose fields say what each holds.
    /// Then the register stack, which the derived trace leaves to the walk
    /// of the frames (#906, #908, [`trace_frames`]): each frame's code
    /// (once for a run of frames that share it, #983), closure and live
    /// registers reported, and its dead registers cleared.
    fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
        Trace::trace(self, visitor);
        self.execution.trace_frames(visitor);
    }
}

/// What `test_support::collect_with_a_frame_at_an_unmapped_pc` does (#905):
/// on a fresh machine, push a frame of code whose map index has no map at
/// the frame's pc, the pc after a `LoadImmediate`, which is what a compiler
/// that missed a suspension point would leave; then collect, as a library
/// load's collection does, outside any run (`collect_for_loader`), whose
/// walk of the frames meets it. A check build panics there, naming
/// the frame ([`unmapped_pc`]). A plain release build keeps every register
/// of the frame, though the code's one map calls them all dead; this
/// answers whether both still hold what they held.
#[cfg(feature = "test-support")]
pub(crate) fn collect_with_a_frame_at_an_unmapped_pc() -> bool {
    use crate::types::CodeObject;
    use crate::types::CodeObjectId;
    use crate::types::code_object::{Arity, RegisterMaps};
    use crate::types::instruction::Instruction;
    use std::sync::Arc;

    let mut state = VmState::on_a_fresh_heap();
    let instructions = vec![
        Instruction::LoadImmediate {
            dst: 0,
            val: TaggedValue::fixnum(1),
        },
        Instruction::Move { dst: 1, src: 0 },
        Instruction::Return { val: 1 },
    ];
    let never = RegisterMaps::NEVER;
    // One map, of no live register, at every pc but 1.
    let index = vec![0, never, 0, 0].into_boxed_slice();
    let id = state.load(CodeObject {
        body: CodeBody {
            id: CodeObjectId::label(),
            name: Some(Arc::from("unmapped-pc-control")),
            escaped: Default::default(),
            instructions,
            num_regs: 2,
            arity: Arity::Fixed(0),
            num_free: 0,
            source_map: Vec::new(),
            register_roots: Some(RegisterMaps::from_parts(index, Arc::from([0]), 1)),
        },
        links: patina_core::LinkTable::empty(),
        constants: Vec::new(),
    });
    let code = state.code_ref(id).expect("the control's code is loaded");
    let base = state
        .push_frame(code, CallFrame::NO_CLOSURE, 0)
        .expect("room for the control's frame");
    let held = [TaggedValue::fixnum(1), TaggedValue::fixnum(2)];
    for (reg, value) in (0..).zip(held) {
        state.execution.set_top(base, reg, value);
    }
    state.execution.set_pc(1);
    super::collect_for_loader(&mut state);
    (0..).zip(held).all(|(reg, value)| state.reg(reg) == value)
}

/// The walk's own arithmetic (#906): which registers a window's scan hands
/// on and which it clears, and what the walk does with a register outside
/// every window. What a collection then keeps and frees is
/// `trace_sentinel_tests.rs`'s.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::code_object::Arity;
    use crate::types::{CodeObject, CodeObjectId};
    use std::rc::Rc;

    /// A window of `len` registers, register `r` holding the fixnum `r`.
    fn window(len: usize) -> Vec<ValueSlot> {
        (0..len as i64)
            .map(|reg| ValueSlot::new(TaggedValue::fixnum(reg)))
            .collect()
    }

    /// The registers `scan_window` hands to `live`, by number, in the order
    /// it hands them, with the runs it handed them in.
    fn scan(
        window: &[ValueSlot],
        roots: &[u64],
        dropped: Option<usize>,
    ) -> (Vec<usize>, Vec<std::ops::Range<usize>>) {
        let mut reported = Vec::new();
        let mut runs = Vec::new();
        let mut live = |run: &[ValueSlot]| {
            // Where the run lies in the window: the walk reports each
            // register where it lives, not a copy.
            let start = window
                .iter()
                .position(|slot| std::ptr::eq(slot, &run[0]))
                .expect("a run of the window's own slots");
            assert!(std::ptr::eq(&window[start..start + run.len()], run));
            reported.extend(start..start + run.len());
            runs.push(start..start + run.len());
        };
        scan_window(window, roots, dropped, &mut live);
        (reported, runs)
    }

    /// Against the definition, register by register, over windows on both
    /// sides of each word boundary, maps narrower and wider than the window,
    /// and each register dropped in turn: `scan_window` hands on exactly
    /// the registers whose bit is set and that the control does not drop,
    /// each once and in order, in maximal runs, none empty; it leaves those
    /// holding what they held; and it overwrites every other register.
    #[test]
    fn a_windows_scan_reports_what_its_map_keeps_and_clears_the_rest() {
        // A fixed sequence of words, of every density.
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut maps: Vec<Vec<u64>> = vec![
            vec![0],
            vec![u64::MAX],
            vec![u64::MAX, u64::MAX, u64::MAX],
            vec![1 << 63, 1],
            vec![!(1 << 63), !1],
        ];
        for words in 1..=3 {
            for _ in 0..8 {
                maps.push((0..words).map(|_| next()).collect());
                maps.push((0..words).map(|_| next() & next()).collect());
                maps.push((0..words).map(|_| next() | next()).collect());
            }
        }
        for len in [0, 1, 2, 3, 17, 63, 64, 65, 127, 128, 129, 130, 200] {
            for roots in &maps {
                let kept = |reg: usize| {
                    roots
                        .get(reg / 64)
                        .is_some_and(|word| word & (1 << (reg % 64)) != 0)
                };
                for dropped in std::iter::once(None).chain((0..len).map(Some)) {
                    let registers = window(len);
                    let (reported, runs) = scan(&registers, roots, dropped);
                    let expected: Vec<usize> = (0..len)
                        .filter(|&reg| kept(reg) && dropped != Some(reg))
                        .collect();
                    assert_eq!(
                        reported, expected,
                        "{len} registers, {roots:x?}, {dropped:?}"
                    );
                    for pair in runs.windows(2) {
                        assert!(
                            pair[0].end < pair[1].start,
                            "runs {runs:?} are not maximal: {len} registers, {roots:x?}"
                        );
                    }
                    assert!(runs.iter().all(|run| !run.is_empty()));
                    for (reg, slot) in registers.iter().enumerate() {
                        let held = if expected.contains(&reg) {
                            TaggedValue::fixnum(reg as i64)
                        } else {
                            RETIRED
                        };
                        assert_eq!(slot.get(), held, "r{reg} of {len}, {roots:x?}, {dropped:?}");
                    }
                }
            }
        }
    }

    /// Hand-built code, which has no maps and keeps every register.
    fn code(num_regs: u16) -> Rc<CodeObject> {
        Rc::new(CodeObject {
            body: CodeBody {
                id: CodeObjectId::label(),
                name: None,
                escaped: Default::default(),
                instructions: Vec::new(),
                num_regs,
                arity: Arity::Fixed(0),
                num_free: 0,
                source_map: Vec::new(),
                register_roots: None,
            },
            links: patina_core::LinkTable::empty(),
            constants: Vec::new(),
        })
    }

    /// A collection's walk reports, for every frame, its code word (unless
    /// the frame above's report left the same word, below), its closure
    /// and its registers, each where it lives, and nothing else:
    /// the header's other words are not values, and no word lies outside a
    /// frame (#714, #908). The code word is a slot since #942. A visitor
    /// with no heap reads no maps, and has every register reported (#943).
    #[test]
    fn the_walk_reports_each_frames_code_closure_and_registers() {
        #[derive(Default)]
        struct Seen {
            slots: Vec<i64>,
            walks: patina_core::TreeWalks,
        }
        // SAFETY: test-only. It stores into no slot, answers its own walk
        // state, and lends no heap.
        unsafe impl patina_core::GcSlotVisitor<patina_core::CoreModel> for Seen {
            fn slot(&mut self, slot: &patina_core::HeapSlot) {
                self.slots
                    .push(TaggedValue::fixnum_of(slot.load()).unwrap());
            }
            fn pinned(&mut self, _word: patina_core::Word) {}
            fn host(&mut self, _id: patina_core::heap::HostId) {
                unreachable!("a frame walk reports no host payload")
            }
            fn ephemeron(
                &mut self,
                _ephemeron: patina_core::Address,
                _key: &patina_core::HeapSlot,
                _datum: &patina_core::HeapSlot,
            ) {
                unreachable!("a frame walk reports no ephemeron")
            }
            fn walks(&mut self) -> &mut patina_core::TreeWalks {
                &mut self.walks
            }
        }
        // Two frames, of 4 and 3 registers. Each code word, closure word and
        // register holds a fixnum of its own: 300 and 301 for the code words
        // (stand-ins for descriptors), 100 and 200 for the closures, and the
        // registers 0 to 6 from the bottom.
        let (lower, upper) = (code(4), code(3));
        let mut stack = <FrameStack>::default();
        let mut next = 0;
        for (code, word, closure) in [(&lower, 300, 100), (&upper, 301, 200)] {
            let n = code.num_regs;
            let code = CodeRef::hand_built(TaggedValue::fixnum(word), code);
            let base = stack
                .push(code, TaggedValue::fixnum(closure), 0, n, TaggedValue::NULL)
                .expect("a vector grows");
            for slot in &stack.words()[base..base + n as usize] {
                slot.set(TaggedValue::fixnum(next));
                next += 1;
            }
        }
        let mut seen = Seen::default();
        trace_frames(&stack, &mut seen);
        // The top frame first: its code word and closure, then its
        // registers.
        assert_eq!(seen.slots, [301, 200, 4, 5, 6, 300, 100, 0, 1, 2, 3]);

        // A capture's pass reports nothing and, for code it reads no body
        // of, clears only the hole, in the top frame.
        let heap = Heap::new();
        retire_snapshot(stack.words(), stack.base(), Some(1), &heap);
        let words: Vec<_> = stack.words().iter().map(|slot| slot.get()).collect();
        let cleared = TaggedValue::UNSPECIFIED;
        assert_eq!(words[stack.base() + 1], cleared);
        assert_eq!(
            words.iter().filter(|&&word| word == cleared).count(),
            1,
            "only the hole is cleared"
        );
        retire_snapshot(&[], 0, Some(1), &heap);
    }

    /// A run of frames that share a code word reports it once, the first
    /// frame walked (the top of the run), and a word reported again after a
    /// different one (#983). A visitor that rewrites the word it is shown
    /// is shown every frame's, since the next frame's word then differs
    /// from the one the visit left.
    #[test]
    fn a_run_of_frames_in_one_code_reports_its_code_word_once() {
        struct Codes {
            slots: Vec<i64>,
            rewrite: bool,
            walks: patina_core::TreeWalks,
        }
        // SAFETY: test-only. Rewriting, it stores a fixnum core made
        // (`to_word`) over a frame's code word or closure, which the first
        // clause's per-slot identity does not allow: the frames are
        // hand-built over fixnum stand-ins and never dispatched, and the
        // stack is dropped after the walk, so nothing reads a stored word as
        // code. It answers its own walk state, and lends no heap.
        unsafe impl patina_core::GcSlotVisitor<patina_core::CoreModel> for Codes {
            fn slot(&mut self, slot: &patina_core::HeapSlot) {
                let word = TaggedValue::fixnum_of(slot.load()).unwrap();
                self.slots.push(word);
                if self.rewrite {
                    slot.store(TaggedValue::fixnum(word + 1000).to_word());
                }
            }
            fn pinned(&mut self, _word: patina_core::Word) {}
            fn host(&mut self, _id: patina_core::heap::HostId) {
                unreachable!("a frame walk reports no host payload")
            }
            fn ephemeron(
                &mut self,
                _ephemeron: patina_core::Address,
                _key: &patina_core::HeapSlot,
                _datum: &patina_core::HeapSlot,
            ) {
                unreachable!("a frame walk reports no ephemeron")
            }
            fn walks(&mut self) -> &mut patina_core::TreeWalks {
                &mut self.walks
            }
        }
        // Five frames of no registers, bottom first: code words 300, 300,
        // 301, 300, 300, and closures 100 to 104.
        let body = code(0);
        let build = || {
            let mut stack = <FrameStack>::default();
            for (i, word) in [300, 300, 301, 300, 300].into_iter().enumerate() {
                let code = CodeRef::hand_built(TaggedValue::fixnum(word), &body);
                stack
                    .push(
                        code,
                        TaggedValue::fixnum(100 + i as i64),
                        0,
                        0,
                        TaggedValue::NULL,
                    )
                    .expect("a vector grows");
            }
            stack
        };
        let stack = build();
        let mut seen = Codes {
            slots: Vec::new(),
            rewrite: false,
            walks: patina_core::TreeWalks::default(),
        };
        trace_frames(&stack, &mut seen);
        assert_eq!(seen.slots, [300, 104, 103, 301, 102, 300, 101, 100]);

        let stack = build();
        let mut seen = Codes {
            slots: Vec::new(),
            rewrite: true,
            walks: patina_core::TreeWalks::default(),
        };
        trace_frames(&stack, &mut seen);
        assert_eq!(
            seen.slots,
            [300, 104, 300, 103, 301, 102, 300, 101, 300, 100],
            "a rewriting visitor is shown every frame's code word"
        );
    }
}
