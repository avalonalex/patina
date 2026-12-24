//! Continuation-related types: prompt frames, dynamic-wind records,
//! captured extents and captured (delimited) continuations.
//!
//! See VM_ISA.md §6 and VM_RUNTIME.md §continuations.

use super::{Depth, Reg};
use patina_core::Trace;
use patina_core::heap::{Heap, VectorElements};
use patina_core::tagged_value::TaggedValue;
use std::marker::PhantomData;

/// An entry on the prompt stack, recording the dynamic context needed to
/// handle an `AbortToPrompt` or to restore after normal return.
///
/// Created by `call-with-continuation-prompt`, popped on normal return or abort.
///
/// Its trace reports the tag and the handler, pinned. A captured one is
/// words in a heap vector ([`Extent`], #944), which the collector traces as
/// it traces any vector.
#[derive(Debug, Clone, Copy, Trace)]
pub struct PromptFrame {
    /// The prompt tag (opaque heap object, compared by identity).
    pub tag: TaggedValue,

    /// `ExecutionState::depth()` at the point where the prompt was established.
    /// `AbortToPrompt` unwinds to this depth.
    #[trace(skip, reason = "a frame depth")]
    pub(crate) stack_depth: Depth,

    /// The handler procedure, called with the abort's values in tail
    /// position (#1029); `#f` for the default handler, which the abort
    /// supplies (`abort_to_prompt`).
    pub handler: TaggedValue,

    /// Register in the prompt-establishing frame where the normal return value
    /// (or the handler's return value) should be written.
    #[trace(skip, reason = "a register number")]
    pub dst: Reg,

    /// `ExecutionState::dynamic_winds.len()` at the time the prompt was pushed.
    /// Used to run the correct subset of wind hooks during unwinding.
    #[trace(skip, reason = "a depth")]
    pub dynamic_wind_depth: usize,

    /// `ExecutionState::exception_handlers.len()` at the time the prompt was pushed:
    /// the handler stack the prompt's *own* call had, which is also the one
    /// its handler runs under, and the boundary an abort unwinds to (#162) and
    /// a delimited capture starts from (#163).
    ///
    /// Recorded rather than inferred from `stack_depth`, for the reason
    /// `dynamic_wind_depth` is recorded: a frame depth does not identify a
    /// handler's extent. Two different extents share one depth — a
    /// `with-exception-handler` in **tail position** of a prompt body installs
    /// at the prompt's own depth because the body frame is already popped, and
    /// so does a handler whose thunk **tail-calls** `call-with-continuation-prompt`.
    /// The first is inside the prompt and the second encloses it. Only the
    /// length taken at push time tells them apart.
    #[trace(skip, reason = "a depth")]
    pub exception_handler_depth: usize,

    /// How many of those handlers were installed further down than the prompt.
    /// The others were installed at its own depth: its call was the end of their
    /// thunks. What an abort finds at that depth can also have been installed
    /// there since, in the place of one from further down that was lost (#922),
    /// and by this count it knows the two apart
    /// (`ExecutionState::displace_handlers`).
    #[trace(skip, reason = "a depth")]
    pub handlers_below: usize,
}

/// The VM's own wind record (GC stage 4e.4, #944; D5 on #782): the
/// `dynamic-wind` call's identity, its two thunks, and the handler stack the
/// call was made under, as an [`Extent`] of heap words. Core's
/// `WindRecord<H>`, whose handlers are an `Rc<[H]>`, stays the tree-walker's
/// until 4f.
///
/// A record is `Copy`: four words, the handlers by reference. A record
/// cloned into a continuation shares its handler vector with the live
/// stack's, as the `Rc` was shared until 4e.4, and nothing writes a
/// published vector.
///
/// The handlers' saved depths are the installing frame depths.
/// `install_thunk_handlers` clamps them before making the stack live;
/// composable invocation relocates them with the captured frames.
///
/// Its trace reports both thunks and the handler vector, pinned: a handler
/// reachable only from a record is live for as long as the record can still
/// run a thunk.
#[derive(Debug, Clone, Copy, Trace)]
pub struct DynamicWindRecord {
    /// Identity of the `dynamic-wind` call this record came from, minted by
    /// core's counter (`next_dynamic_wind_id`), which both backends share.
    /// Compare stack prefixes positionally: an id may repeat within one
    /// live stack once a composable continuation appends its records.
    #[trace(skip, reason = "a number minted per `dynamic-wind` call")]
    pub id: u64,
    /// The "before" thunk to call when entering this dynamic extent.
    pub before: TaggedValue,
    /// The "after" thunk to call when leaving this dynamic extent.
    pub after: TaggedValue,
    /// The exception handlers installed where `dynamic-wind` was called
    /// (R7RS 6.10, 6.11): a thunk a continuation jump runs gets *this*
    /// stack, not the jump site's (Track L §6, the `finally` rule).
    pub handlers: Extent<ExceptionHandler>,
}

impl DynamicWindRecord {
    /// A record with a fresh identity for a `dynamic-wind` call made under
    /// `handlers`.
    pub fn new(
        before: TaggedValue,
        after: TaggedValue,
        handlers: Extent<ExceptionHandler>,
    ) -> Self {
        Self {
            id: patina_core::next_dynamic_wind_id(),
            before,
            after,
            handlers,
        }
    }
}

/// A captured extent: a stack of prompts, wind records or handlers, outermost
/// first, as the words of one heap vector that nothing writes after it is
/// made (GC stage 4e.4, #944; decision 18's interim shape, "winds, handlers
/// and prompts as separate immutable heap objects").
///
/// The live stacks stay Rust `Vec`s (D5 on #782). A capture writes each
/// stack it keeps into a vector ([`Extent::capture`]), and an arrival reads
/// it back ([`Extent::read_into`]), where the clones of `Vec`s were until
/// 4e.4. A record is [`ExtentEntry::WORDS`] words, each a value or a fixnum,
/// so the collector traces the vector as it traces any other, and charges it
/// as heap bytes at its allocation.
///
/// The empty extent is no vector: `()`, which every empty capture shares
/// and which allocates nothing (in place of `EMPTY_HANDLERS`, the shared
/// empty `Rc` slice a thread-local held until 4e.4).
///
/// No program can reach the vector: only the machine's records and
/// continuations hold it, so its immutability is the machine's own rule,
/// as a continuation's frames' are.
#[derive(Debug, Trace)]
pub struct Extent<T> {
    /// The vector, or `()` for the empty extent.
    words: TaggedValue,
    #[trace(skip, reason = "the record type the words encode, which holds nothing")]
    entry: PhantomData<fn() -> T>,
}

impl<T> Clone for Extent<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Extent<T> {}

/// A record an [`Extent`] holds, and how it is written as words.
pub trait ExtentEntry: Copy {
    /// How many words one record takes.
    const WORDS: usize;
    /// Append the record's words to `out`.
    fn write(&self, out: &mut Vec<TaggedValue>);
    /// The record the [`Self::WORDS`] words of `words` from `start` hold.
    fn read(words: VectorElements<'_>, start: usize) -> Self;
}

/// A count or a byte offset, as a fixnum word.
#[inline(always)]
pub(crate) fn count_word(n: usize) -> TaggedValue {
    TaggedValue::fixnum(n as i64)
}

/// The count a word written by [`count_word`] holds.
#[inline(always)]
fn word_count(word: TaggedValue) -> usize {
    word.as_fixnum()
        .expect("an extent's count word is a fixnum") as usize
}

impl ExtentEntry for ExceptionHandler {
    const WORDS: usize = 2;
    fn write(&self, out: &mut Vec<TaggedValue>) {
        let ExceptionHandler {
            handler,
            stack_depth,
        } = *self;
        out.extend([handler, count_word(stack_depth.bytes())]);
    }
    fn read(words: VectorElements<'_>, start: usize) -> Self {
        let [handler, stack_depth] = words.array(start);
        ExceptionHandler {
            handler,
            stack_depth: Depth::of_bytes(word_count(stack_depth)),
        }
    }
}

impl ExtentEntry for PromptFrame {
    const WORDS: usize = 7;
    fn write(&self, out: &mut Vec<TaggedValue>) {
        let PromptFrame {
            tag,
            stack_depth,
            handler,
            dst,
            dynamic_wind_depth,
            exception_handler_depth,
            handlers_below,
        } = *self;
        out.extend([
            tag,
            count_word(stack_depth.bytes()),
            handler,
            count_word(dst as usize),
            count_word(dynamic_wind_depth),
            count_word(exception_handler_depth),
            count_word(handlers_below),
        ]);
    }
    fn read(words: VectorElements<'_>, start: usize) -> Self {
        let [
            tag,
            stack_depth,
            handler,
            dst,
            dynamic_wind_depth,
            exception_handler_depth,
            handlers_below,
        ] = words.array(start);
        PromptFrame {
            tag,
            stack_depth: Depth::of_bytes(word_count(stack_depth)),
            handler,
            dst: word_count(dst) as Reg,
            dynamic_wind_depth: word_count(dynamic_wind_depth),
            exception_handler_depth: word_count(exception_handler_depth),
            handlers_below: word_count(handlers_below),
        }
    }
}

impl ExtentEntry for DynamicWindRecord {
    const WORDS: usize = 4;
    fn write(&self, out: &mut Vec<TaggedValue>) {
        let DynamicWindRecord {
            id,
            before,
            after,
            handlers,
        } = *self;
        out.extend([count_word(id as usize), before, after, handlers.words]);
    }
    fn read(words: VectorElements<'_>, start: usize) -> Self {
        let [id, before, after, handlers] = words.array(start);
        DynamicWindRecord {
            id: word_count(id) as u64,
            before,
            after,
            handlers: Extent::from_words(handlers),
        }
    }
}

impl<T: ExtentEntry> Extent<T> {
    /// The empty extent, which every empty capture shares.
    pub const EMPTY: Extent<T> = Extent {
        words: TaggedValue::NULL,
        entry: PhantomData,
    };

    /// The extent whose vector, or `()`, is `words`.
    fn from_words(words: TaggedValue) -> Self {
        debug_assert!(words.is_null() || words.is_vector());
        Extent {
            words,
            entry: PhantomData,
        }
    }

    /// The word the extent is held by: its vector, or `()`.
    pub fn word(self) -> TaggedValue {
        self.words
    }

    /// An extent of `records`, outermost first: a vector made in `heap` and
    /// charged there, or [`Self::EMPTY`] for none, which allocates nothing.
    /// The vector is held only by what the caller stores it in, so it is
    /// stored before the next safe point: by the same instruction, as every
    /// caller does.
    pub fn capture(heap: &mut Heap, records: &[T]) -> Self {
        if records.is_empty() {
            return Self::EMPTY;
        }
        let mut words = Vec::with_capacity(records.len() * T::WORDS);
        for record in records {
            record.write(&mut words);
        }
        Self::from_words(heap.alloc_vector(words))
    }

    /// The extent's words, read in `heap`.
    fn elements(self, heap: &Heap) -> VectorElements<'_> {
        if self.words.is_null() {
            VectorElements::EMPTY
        } else {
            heap.vector_elements(self.words)
        }
    }

    /// Whether the extent holds no record.
    pub fn is_empty(self) -> bool {
        self.words.is_null()
    }

    /// How many records the extent holds.
    pub fn len(self, heap: &Heap) -> usize {
        self.elements(heap).len() / T::WORDS
    }

    /// The record at `index`, outermost first, if there is one.
    pub fn get(self, heap: &Heap, index: usize) -> Option<T> {
        let words = self.elements(heap);
        (index < words.len() / T::WORDS).then(|| T::read(words, index * T::WORDS))
    }

    /// Each record, outermost first.
    pub fn iter(self, heap: &Heap) -> impl Iterator<Item = T> + use<'_, T> {
        let words = self.elements(heap);
        (0..words.len() / T::WORDS).map(move |index| T::read(words, index * T::WORDS))
    }

    /// Replace `into`'s records with the extent's: an arrival's read, which
    /// keeps `into`'s buffer.
    pub fn read_into(self, heap: &Heap, into: &mut Vec<T>) {
        into.clear();
        into.extend(self.iter(heap));
    }
}

impl Extent<DynamicWindRecord> {
    /// Each record's identity, outermost first: what a jump's travel
    /// compares with the live stack's (`next_wind_step_by_id`).
    pub fn ids(self, heap: &Heap) -> impl ExactSizeIterator<Item = u64> + '_ {
        let words = self.elements(heap);
        (0..words.len() / DynamicWindRecord::WORDS)
            .map(move |index| word_count(words.at(index * DynamicWindRecord::WORDS)) as u64)
    }
}

/// An installed exception handler (from `with-exception-handler`).
///
/// Handlers form a stack on `VmState`. When `raise` is called, the
/// topmost handler is popped and invoked with the exception object.
/// When the thunk returns normally, handlers installed at depths >= the
/// returning frame's depth are popped.
///
/// Its trace reports the handler, pinned, as [`PromptFrame`]'s does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Trace)]
pub struct ExceptionHandler {
    /// The handler procedure: called as `(handler condition)`.
    pub handler: TaggedValue,
    /// `ExecutionState::depth()` at the time the handler was installed.
    /// Used to pop the handler when the thunk returns normally.
    #[trace(skip, reason = "a frame depth")]
    pub(crate) stack_depth: Depth,
}

// ── A continuation's payload ────────────────────────────────────────────
//
// A continuation is one heap object, a header and a run of words (GC stage
// 4e.5, #945; in the collector's blocks since 5d.6, #1056), of one of two
// kinds, a full one and a delimited one (core's
// `heap/block_continuations.rs`), which the collector traces word by word
// and charges as heap bytes when it is made (D6 on #782). The words are laid
// out here:
//
//   0  dynamic winds  an extent: a heap vector, or `()` (#944)
//   1  prompts        an extent
//   2  handlers       an extent
//   3  base           the copy's top frame's first register, a word index
//   4  deliver_reg    the hole: a register number, or `#f` for none
//   5…7               three words of the kind's own (below): fixnums,
//                     but a full one's word 5, its exit status, is `#f`
//                     unless it is an exit's target
//   8…                a full one's re-entry boundary ids, as many as word 7
//                     says; then the copy of the stack, frames and
//                     registers (#908), every word a value or a fixnum
//
// The copy's top frame keeps its pc in its header, where a frame below the
// top does (`FrameStack::words_to_copy`), so nothing else records it.
//
// Nothing writes the words after the object is made, so a capture is
// immutable by construction and a continuation can be invoked any number
// of times. No program can reach a payload: only the machine reads one, by
// its object (`Heap::vm_continuation_words`), through a handle that is
// rooted where it is read, in a register or a stub frame's window, or held
// within one instruction (`docs/GC_DESIGN.md` §7).
//
// Until 4e.5 a continuation was a Rust struct in an `Rc`, in one of two weak
// side tables on `VmState`, behind a heap handle charged the snapshot's
// size; its payload was traced only once marking reached the handle, and
// pruned after marking when it had not.

/// The words of a continuation's head, both kinds: the five shared and the
/// three of the kind's own.
pub(crate) const HEAD_WORDS: usize = 8;

const WINDS: usize = 0;
const PROMPTS: usize = 1;
const HANDLERS: usize = 2;
const BASE: usize = 3;
const DELIVER: usize = 4;
// A full continuation's.
const EXIT: usize = 5;
const FLAGS: usize = 6;
const REENTRY: usize = 7;
// A delimited continuation's.
const DEPTH: usize = 5;
const WIND_DEPTH: usize = 6;
const HANDLER_DEPTH: usize = 7;

/// `FLAGS`' bits.
const ABORT_LANDING: usize = 1;
const STACK_RESERVE_OPEN: usize = 2;

/// An optional count as a word: a fixnum, or `#f` for none.
#[inline(always)]
fn option_word(n: Option<usize>) -> TaggedValue {
    n.map_or(TaggedValue::FALSE, count_word)
}

/// The optional count a word written by [`option_word`] holds.
#[inline(always)]
fn word_option(word: TaggedValue) -> Option<usize> {
    word.as_fixnum().map(|n| n as usize)
}

/// A continuation's copy of the stack, read in the heap: its words, frames
/// and registers bottom first, and its top frame's first register, 0 for
/// none. What an arrival copies into the live stack's reservation and a
/// re-entry appends to it.
#[derive(Clone, Copy)]
pub(crate) struct StackCopy<'a> {
    pub(crate) words: VectorElements<'a>,
    pub(crate) base: usize,
}

impl StackCopy<'_> {
    /// What the copy holds in bytes.
    pub(crate) fn bytes(&self) -> usize {
        self.words.len() * size_of::<TaggedValue>()
    }
}

/// The copy of the stack in `payload`, whose head ends at `at`.
fn stack_copy(payload: VectorElements<'_>, at: usize) -> StackCopy<'_> {
    StackCopy {
        words: payload.after(at),
        base: word_count(payload.at(BASE)),
    }
}

/// The three extents of a head, in the order of its words.
#[inline(always)]
fn extents_of(
    payload: VectorElements<'_>,
) -> (
    Extent<DynamicWindRecord>,
    Extent<PromptFrame>,
    Extent<ExceptionHandler>,
) {
    (
        Extent::from_words(payload.at(WINDS)),
        Extent::from_words(payload.at(PROMPTS)),
        Extent::from_words(payload.at(HANDLERS)),
    )
}

/// A full (non-delimited) continuation captured by `call/cc`, as the head
/// of its payload says: its extents and its scalars, read out of the
/// object's words (`VmContinuation::read`) or written into them
/// (`VmContinuation::begin_payload`). A `Copy` value of a few words, which
/// a caller reads where it needs one and holds within one instruction: the
/// extents are values only the object holds.
///
/// Invoking it replaces the entire call stack (non-composable).
#[derive(Debug, Clone, Copy)]
pub struct VmContinuation {
    /// Dynamic-wind records active at capture time.
    pub dynamic_winds: Extent<DynamicWindRecord>,

    /// Prompt stack at capture time (for restoring barrier state).
    pub prompt_stack: Extent<PromptFrame>,

    /// Exception handler stack at capture time.
    pub exception_handlers: Extent<ExceptionHandler>,

    /// Register in the top frame where the delivered value should be written
    /// when the continuation is invoked. This is the `dst` register from the
    /// `Call call/cc` instruction that captured the continuation.
    pub deliver_reg: Reg,

    /// `Some` for the target an `exit` travels to: arriving at it ends the
    /// process with this status instead of restoring a machine, since there is
    /// none to restore — every frame, extent, prompt and handler is empty.
    pub exit_status: Option<i32>,

    /// `true` for the landing an abort travels to when it has an extent to
    /// leave (`abort_to_prompt`). Every step of that travel is a transfer,
    /// not only the first, and `ResumeWindJump` reads this to park each one as
    /// such (`VmState::pending_transfer`, #342).
    pub abort_landing: bool,

    /// Whether the stack's reserve was open where this was captured (#907):
    /// `true` in the extent of a handler for `&stack-exhausted`, which has
    /// the last MiB under the cap, and `false` anywhere else. Arriving puts
    /// the limit back to what this says (`VmState::stack_limit_after_arrival`),
    /// as it puts back the handler stack: a `guard` whose clauses all decline
    /// re-enters its handler to raise the condition again, and finds the
    /// reserve open again.
    pub stack_reserve_open: bool,
}

impl VmContinuation {
    /// The words of this head, for a payload whose next `reentry` words are
    /// the ids of the re-entry boundaries the machine is inside
    /// (`VmState::reentry`), and whose copy of the stack, after them, has
    /// its top frame's first register at `base`.
    ///
    /// The ids are copied into the payload, where the snapshot shared the
    /// machine's `Rc` until 4e.5, or a thread-local's empty one
    /// (`EMPTY_REENTRY`): most captures happen inside none, and take no
    /// word for them.
    pub(crate) fn words(&self, reentry: usize, base: usize) -> [TaggedValue; HEAD_WORDS] {
        let VmContinuation {
            dynamic_winds,
            prompt_stack,
            exception_handlers,
            deliver_reg,
            exit_status,
            abort_landing,
            stack_reserve_open,
        } = *self;
        let flags = if abort_landing { ABORT_LANDING } else { 0 }
            | if stack_reserve_open {
                STACK_RESERVE_OPEN
            } else {
                0
            };
        [
            dynamic_winds.word(),
            prompt_stack.word(),
            exception_handlers.word(),
            count_word(base),
            count_word(deliver_reg as usize),
            exit_status.map_or(TaggedValue::FALSE, |status| {
                TaggedValue::fixnum(status as i64)
            }),
            count_word(flags),
            count_word(reentry),
        ]
    }

    /// The head `payload` begins with, a full continuation's.
    pub(crate) fn read(payload: VectorElements<'_>) -> Self {
        let (dynamic_winds, prompt_stack, exception_handlers) = extents_of(payload);
        let flags = word_count(payload.at(FLAGS));
        VmContinuation {
            dynamic_winds,
            prompt_stack,
            exception_handlers,
            deliver_reg: word_count(payload.at(DELIVER)) as Reg,
            exit_status: payload.at(EXIT).as_fixnum().map(|status| status as i32),
            abort_landing: flags & ABORT_LANDING != 0,
            stack_reserve_open: flags & STACK_RESERVE_OPEN != 0,
        }
    }

    /// The re-entry boundaries the continuation was captured inside,
    /// outermost first (`VmState::reentry`): a jump to it from inside
    /// boundaries it does not share leaves them — their Rust primitives are
    /// abandoned — whatever the frame depths say; see `step_wind_jump`.
    pub(crate) fn reentry(payload: VectorElements<'_>) -> impl ExactSizeIterator<Item = u64> + '_ {
        let n = word_count(payload.at(REENTRY));
        payload
            .range(HEAD_WORDS..HEAD_WORDS + n)
            .map(|id| word_count(id) as u64)
    }

    /// The copy of the whole register stack at capture time, frames and
    /// registers (#908).
    pub(crate) fn stack(payload: VectorElements<'_>) -> StackCopy<'_> {
        stack_copy(payload, HEAD_WORDS + word_count(payload.at(REENTRY)))
    }
}

/// A captured delimited continuation (created by `AbortToPrompt` or
/// `CaptureComposable`), as the head of its payload says: as a full one's
/// [`VmContinuation`] is.
///
/// Its payload holds a copy of the register stack's slice between the prompt
/// and the capture site, as a stack of its own (#908): invoking the
/// continuation appends its words to the live stack, and writes one of them,
/// the outermost frame's distance to its new caller.
#[derive(Debug, Clone, Copy)]
pub struct VmDelimitedContinuation {
    /// Dynamic-wind records active within the captured slice.
    pub dynamic_winds: Extent<DynamicWindRecord>,

    /// Register in the innermost captured frame where invoking this
    /// continuation delivers its value: the hole the captured computation is
    /// waiting on, which is the `dst` of the call that captured it. The
    /// delimited twin of [`VmContinuation::deliver_reg`].
    ///
    /// It is what makes `(k v)` mean anything. The captured frames resume at
    /// the instruction *after* that call, so a value written anywhere else is
    /// one the resumed computation never reads.
    ///
    /// `None` when the stack is empty — nothing stood between the capture and
    /// its prompt, because an `abort-current-continuation` in tail position of
    /// the prompt body has already popped the body's frame. The continuation
    /// is then the identity and `(k v)` is `v`.
    pub deliver_reg: Option<Reg>,

    /// `ExecutionState::depth()` the captured slice started at — the prompt's
    /// own depth. Invoking the continuation lands its outermost frame
    /// somewhere else, and this is what the difference is measured from: the
    /// depths recorded in `prompt_stack` and `exception_handlers` below are
    /// relative to the stack at capture and have to be shifted by it. The
    /// frames themselves need no such shift, since each records a distance
    /// to its caller (#908).
    pub(crate) depth_at_capture: Depth,

    /// `dynamic_winds.len()` and `exception_handlers.len()` the captured
    /// slices started at. The carried prompts record positions in *those*
    /// stacks too — a `PromptFrame` names three depths, not one — and an
    /// abort to a carried prompt truncates all three. Relocating only
    /// `stack_depth` left the other two pointing at the invoke site's stacks:
    /// aborting to a carried prompt ran an enclosing `after` thunk early and
    /// uninstalled handlers that enclose the invoke.
    pub wind_depth_at_capture: usize,
    /// See [`Self::wind_depth_at_capture`].
    pub handler_depth_at_capture: usize,

    /// The prompts established *inside* the captured region — everything above
    /// the prompt this continuation was delimited by.
    ///
    /// Without them a `shift`-like re-entry runs its own body with its own
    /// delimiters missing: resuming a computation that established an inner
    /// prompt and then aborts to it reports "no matching prompt tag" for a
    /// prompt its own code set up (issue #163).
    pub prompt_stack: Extent<PromptFrame>,

    /// The exception handlers installed *inside* the captured region.
    ///
    /// Part of the dynamic environment the captured computation runs in, and
    /// so part of the continuation: a `raise` in the resumed frames must reach
    /// the handler that was live where they were **captured**, not whatever is
    /// live where `(k v)` happened to be called. Racket and Gauche both answer
    /// that way — see `docs/VM_RUNTIME.md` §5.6, which measures it in both,
    /// Gauche's with real `with-exception-handler` rather than through the
    /// continuation marks Racket's handlers are made of.
    ///
    /// Only the handlers inside the captured region, never one installed
    /// outside the prompt (D7 on #782): invoking the continuation under
    /// another handler does not reinstate the capture site's outer one for
    /// the resumed body, which the control-flow matrix's
    /// `resume+outer-handler` rows pin. The records in `dynamic_winds` are
    /// not trimmed so: each carries the whole handler stack of its own
    /// `dynamic-wind` call, outer handlers included, which an escape out of
    /// a resumed region runs its `after` under (both backends today; the
    /// owner's question on #945).
    pub exception_handlers: Extent<ExceptionHandler>,
}

impl VmDelimitedContinuation {
    /// The words of this head, for a payload whose copy of the stack, after
    /// them, has its top frame's first register at `base`, as
    /// [`VmContinuation::words`]'s.
    pub(crate) fn words(&self, base: usize) -> [TaggedValue; HEAD_WORDS] {
        let VmDelimitedContinuation {
            dynamic_winds,
            deliver_reg,
            depth_at_capture,
            wind_depth_at_capture,
            handler_depth_at_capture,
            prompt_stack,
            exception_handlers,
        } = *self;
        [
            dynamic_winds.word(),
            prompt_stack.word(),
            exception_handlers.word(),
            count_word(base),
            option_word(deliver_reg.map(usize::from)),
            count_word(depth_at_capture.bytes()),
            count_word(wind_depth_at_capture),
            count_word(handler_depth_at_capture),
        ]
    }

    /// The head `payload` begins with, a delimited continuation's.
    pub(crate) fn read(payload: VectorElements<'_>) -> Self {
        let (dynamic_winds, prompt_stack, exception_handlers) = extents_of(payload);
        VmDelimitedContinuation {
            dynamic_winds,
            deliver_reg: word_option(payload.at(DELIVER)).map(|reg| reg as Reg),
            depth_at_capture: Depth::of_bytes(word_count(payload.at(DEPTH))),
            wind_depth_at_capture: word_count(payload.at(WIND_DEPTH)),
            handler_depth_at_capture: word_count(payload.at(HANDLER_DEPTH)),
            prompt_stack,
            exception_handlers,
        }
    }

    /// The copy of the frames from the prompt's depth to the capture site,
    /// with their registers, as a stack of its own (#908).
    pub(crate) fn stack(payload: VectorElements<'_>) -> StackCopy<'_> {
        stack_copy(payload, HEAD_WORDS)
    }
}
