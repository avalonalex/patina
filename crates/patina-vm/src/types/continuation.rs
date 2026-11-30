//! Continuation-related types: prompt frames, dynamic-wind records,
//! captured extents and captured (delimited) continuations.
//!
//! See VM_ISA.md §6 and VM_RUNTIME.md §continuations.

use super::{Depth, FrameStack, Reg};
use patina_core::Trace;
use patina_core::heap::Heap;
use patina_core::tagged_value::TaggedValue;
use std::marker::PhantomData;
use std::mem::size_of;
use std::rc::Rc;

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

    /// The handler procedure: called as `(handler abort-val captured-cont)`.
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
    /// The record `words` hold: exactly [`Self::WORDS`] of them.
    fn read(words: &[TaggedValue]) -> Self;
}

/// A count or a byte offset, as a fixnum word.
#[inline(always)]
fn count_word(n: usize) -> TaggedValue {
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
    fn read(words: &[TaggedValue]) -> Self {
        let &[handler, stack_depth] = words else {
            unreachable!("a handler is two words");
        };
        ExceptionHandler {
            handler,
            stack_depth: Depth::of_bytes(word_count(stack_depth)),
        }
    }
}

impl ExtentEntry for PromptFrame {
    const WORDS: usize = 6;
    fn write(&self, out: &mut Vec<TaggedValue>) {
        let PromptFrame {
            tag,
            stack_depth,
            handler,
            dst,
            dynamic_wind_depth,
            exception_handler_depth,
        } = *self;
        out.extend([
            tag,
            count_word(stack_depth.bytes()),
            handler,
            count_word(dst as usize),
            count_word(dynamic_wind_depth),
            count_word(exception_handler_depth),
        ]);
    }
    fn read(words: &[TaggedValue]) -> Self {
        let &[
            tag,
            stack_depth,
            handler,
            dst,
            dynamic_wind_depth,
            exception_handler_depth,
        ] = words
        else {
            unreachable!("a prompt is six words");
        };
        PromptFrame {
            tag,
            stack_depth: Depth::of_bytes(word_count(stack_depth)),
            handler,
            dst: word_count(dst) as Reg,
            dynamic_wind_depth: word_count(dynamic_wind_depth),
            exception_handler_depth: word_count(exception_handler_depth),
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
    fn read(words: &[TaggedValue]) -> Self {
        let &[id, before, after, handlers] = words else {
            unreachable!("a wind record is four words");
        };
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
    fn slice(self, heap: &Heap) -> &[TaggedValue] {
        if self.words.is_null() {
            &[]
        } else {
            heap.vector_slice(self.words)
        }
    }

    /// Whether the extent holds no record.
    pub fn is_empty(self) -> bool {
        self.words.is_null()
    }

    /// How many records the extent holds.
    pub fn len(self, heap: &Heap) -> usize {
        self.slice(heap).len() / T::WORDS
    }

    /// The record at `index`, outermost first, if there is one.
    pub fn get(self, heap: &Heap, index: usize) -> Option<T> {
        let start = index.checked_mul(T::WORDS)?;
        self.slice(heap).get(start..start + T::WORDS).map(T::read)
    }

    /// Each record, outermost first.
    pub fn iter(self, heap: &Heap) -> impl Iterator<Item = T> + use<'_, T> {
        self.slice(heap).chunks_exact(T::WORDS).map(T::read)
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
        self.slice(heap)
            .chunks_exact(DynamicWindRecord::WORDS)
            .map(|words| word_count(words[0]) as u64)
    }
}

/// A captured delimited continuation (created by `AbortToPrompt` or
/// `CaptureComposable`).
///
/// Contains a copy of the register stack's slice between the prompt and the
/// capture site, plus the dynamic-wind records in that slice.
///
/// Its trace (derived, #686): every word of its stack is a slot, as a
/// live register is, and its extents are heap vectors, pinned (#944). The
/// VM traces one only once marking has reached its ref object
/// (`trace_weak_ids`).
#[derive(Debug, Clone, Trace)]
pub struct VmDelimitedContinuation {
    /// The frames from the prompt's depth to the capture site, with their
    /// registers, as a stack of their own (#908): invoking the continuation
    /// appends its words to the live stack, and writes one of them, the
    /// outermost frame's distance to its new caller.
    pub stack: FrameStack,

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
    #[trace(skip, reason = "a register number")]
    pub deliver_reg: Option<Reg>,

    /// `ExecutionState::depth()` the captured slice started at — the prompt's
    /// own depth. Invoking the continuation lands its outermost frame
    /// somewhere else, and this is what the difference is measured from: the
    /// depths recorded in `prompt_stack` and `exception_handlers` below are
    /// relative to the stack at capture and have to be shifted by it. The
    /// frames themselves need no such shift, since each records a distance
    /// to its caller (#908).
    #[trace(skip, reason = "a frame depth")]
    pub(crate) depth_at_capture: Depth,

    /// `dynamic_winds.len()` and `exception_handlers.len()` the captured
    /// slices started at. The carried prompts record positions in *those*
    /// stacks too — a `PromptFrame` names three depths, not one — and an
    /// abort to a carried prompt truncates all three. Relocating only
    /// `stack_depth` left the other two pointing at the invoke site's stacks:
    /// aborting to a carried prompt ran an enclosing `after` thunk early and
    /// uninstalled handlers that enclose the invoke.
    #[trace(skip, reason = "a depth")]
    pub wind_depth_at_capture: usize,
    /// See [`Self::wind_depth_at_capture`].
    #[trace(skip, reason = "a depth")]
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
    /// a resumed region runs its `after` under (both backends today; #945).
    pub exception_handlers: Extent<ExceptionHandler>,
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

/// A full (non-delimited) continuation captured by `call/cc`.
///
/// Invoking it replaces the entire call stack (non-composable).
///
/// Its trace (derived, #686) is a delimited one's: slots, and its extents'
/// vectors pinned.
#[derive(Debug, Clone, Trace)]
pub struct VmContinuation {
    /// A copy of the whole register stack at capture time, frames and
    /// registers (#908).
    pub stack: FrameStack,

    /// Dynamic-wind records active at capture time.
    pub dynamic_winds: Extent<DynamicWindRecord>,

    /// Prompt stack at capture time (for restoring barrier state).
    pub prompt_stack: Extent<PromptFrame>,

    /// Exception handler stack at capture time.
    pub exception_handlers: Extent<ExceptionHandler>,

    /// Register in the top frame where the delivered value should be written
    /// when the continuation is invoked. This is the `dst` register from the
    /// `Call call/cc` instruction that captured the continuation.
    #[trace(skip, reason = "a register number")]
    pub deliver_reg: Reg,

    /// `Some` for the target an `exit` travels to: arriving at it ends the
    /// process with this status instead of restoring a machine, since there is
    /// none to restore — every frame, extent, prompt and handler is empty.
    #[trace(skip, reason = "an exit status")]
    pub exit_status: Option<i32>,

    /// `true` for the landing an abort travels to when it has an extent to
    /// leave (`abort_to_prompt`). Every step of that travel is a transfer,
    /// not only the first, and `ResumeWindJump` reads this to park each one as
    /// such (`VmState::pending_transfer`, #342).
    #[trace(skip, reason = "a flag")]
    pub abort_landing: bool,

    /// The re-entry boundaries the machine was inside when this was captured,
    /// outermost first (`VmState::reentry`). A jump to it from inside
    /// boundaries it does not share leaves them — their Rust primitives are
    /// abandoned — whatever the frame depths say; see `step_wind_jump`.
    #[trace(skip, reason = "re-entry boundary ids")]
    pub reentry: Rc<[u64]>,

    /// Whether the stack's reserve was open where this was captured (#907):
    /// `true` in the extent of a handler for `&stack-exhausted`, which has
    /// the last MiB under the cap, and `false` anywhere else. Arriving puts
    /// the limit back to what this says (`VmState::stack_limit_after_arrival`),
    /// as it puts back the handler stack: a `guard` whose clauses all decline
    /// re-enters its handler to raise the condition again, and finds the
    /// reserve open again.
    #[trace(skip, reason = "a flag")]
    pub stack_reserve_open: bool,
}

impl VmContinuation {
    /// The bytes this snapshot holds, which its heap handle is charged
    /// (`Heap::alloc_vm_continuation_ref`, #606): the `Rc` box it is stored
    /// in and its buffers, the stack's words and its re-entry boundaries.
    /// Its extents are heap vectors since 4e.4 (#944), charged as heap bytes
    /// where [`Extent::capture`] made them, and not counted here.
    pub fn payload_bytes(&self) -> usize {
        let VmContinuation {
            stack,
            dynamic_winds: _,
            prompt_stack: _,
            exception_handlers: _,
            deliver_reg: _,
            exit_status: _,
            abort_landing: _,
            reentry,
            stack_reserve_open: _,
        } = self;
        size_of::<Rc<()>>() * 2
            + size_of::<Self>()
            + stack.buffer_bytes()
            + std::mem::size_of_val::<[u64]>(reentry)
    }
}

impl VmDelimitedContinuation {
    /// As [`VmContinuation::payload_bytes`].
    pub fn payload_bytes(&self) -> usize {
        let VmDelimitedContinuation {
            stack,
            dynamic_winds: _,
            deliver_reg: _,
            depth_at_capture: _,
            wind_depth_at_capture: _,
            handler_depth_at_capture: _,
            prompt_stack: _,
            exception_handlers: _,
        } = self;
        size_of::<Rc<()>>() * 2 + size_of::<Self>() + stack.buffer_bytes()
    }
}
