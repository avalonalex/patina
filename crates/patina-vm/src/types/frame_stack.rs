//! The VM's register stack (#908, GC stage 4d.7b and 4d.7c): frames and
//! their registers interleaved in one buffer of tagged words, which for the
//! machine's own stack is a reservation of address space that never moves.
//!
//! Until 4d.7b the machine kept a vector of `CallFrame`s beside a vector of
//! registers, and a continuation cloned both. Here a frame is a header of
//! five words followed by its registers, in the layout `PRD/GC_PRD.md`
//! §11.1 gives the interpreter, JIT code and captured continuations alike:
//!
//! ```text
//! fp+0   ret      0, or where in compiled code it returns to (#1441)
//! fp+8   link     the distance to the caller in bytes [3–34] | nregs [35–50] | flags [51–62]
//! fp+16  code     the code's descriptor, a value (#942)
//! fp+24  meta     pc [3–31] | return_reg [35–50]
//! fp+32  closure  a value
//! fp+40  r0 … rₙ₋₁
//! ```
//!
//! **Every word is a value.** `ret`, a multiple of eight, `link` and `meta`
//! are fixnums, and `code` is a reference to the code's descriptor (a `T_CODE`
//! object, #1055, #942), which keeps the code's constants and its unit's link
//! table traced while the frame, or a captured copy of it, lives. So a copy of
//! the buffer can be traced word by word, with no knowledge of frames.
//!
//! **`link` is a distance,** so a run of frames can be copied to another
//! place in a buffer, or into a buffer of its own, and still be walked: a
//! delimited continuation's frames are appended with one word fixed up, the
//! outermost frame's distance to its new caller. The bottom frame's
//! distance is its header's size, as if a caller's registers began at the
//! buffer's base, so that a pop is the same subtraction for every frame.
//!
//! **Code liveness follows the marks** (#943). The `code` word is a
//! traced reference, and it is what keeps the frame's code loaded: a unit
//! lives while any of its descriptors is marked, and a frame, or a captured
//! copy of it, marks its descriptor. Until 4e.3 a vector of the frames' code
//! objects beside the buffer kept each frame's unit loaded by its `Rc`
//! count, once for each run of frames that ran the same code, with a flag in
//! the first frame's `link` word and spent runs kept for the next call; it
//! cost a call and its return 20 to 30 instructions (measured 2026-11-24),
//! and went with the counts. A push and a pop now touch the buffer alone.
//!
//! **The top frame's pc is not in its header.** The dispatch loop reads and
//! advances a pc once an instruction, and here that is a field of this
//! type, [`FrameStack::pc`], beside a copy of the top frame's code word and
//! the index of its first register: three loads from fixed offsets, with
//! no bounds check and no decoding. A frame's header holds its pc from the
//! moment another frame is pushed above it, and the top frame's header
//! holds whatever it held last. Everything that reads a pc goes through
//! [`FrameStack::frames`] or [`FrameStack::top`], which answer the field
//! for the top frame, and the type has no other reader, so no caller can
//! see the stale word. A copy is a clone and carries the field with it.
//!
//! **Two buffers.** [`FrameStack`] is written once, over what holds its
//! words ([`Buffer`]). A stack built beside the machine (an abort's
//! landing, a test's) holds them in a vector of its own size, and is what
//! the plain name means; until 4e.5 a captured continuation was one. The
//! machine's stack ([`LiveStack`]) holds them in a reservation the size of
//! its cap ([`Reserved`], 7c): a frame's address holds from its push to its
//! pop, the stack's top is an address the frame-entry check compares with
//! the poll word, and every write that would extend the stack is refused at
//! the reservation's end ([`NoRoom`]) before a word is written. A capture
//! copies out of the reservation into the words of the continuation's heap
//! object ([`FrameStack::words_to_copy`], #945), and an arrival or a
//! delimited re-entry copies back into it from the payload ([`StackCopy`]),
//! at its base or at its top.

use super::code_object::CodeRef;
use super::continuation::StackCopy;
use super::{CallFrame, Reg};
use patina_core::heap::VectorElements;
use patina_core::heap::reservation::Reservation;
use patina_core::tagged_value::TaggedValue;
use patina_core::{Carrier, Trace, ValueSlot};
use std::cell::Cell;
use std::ops::Deref;
use std::pin::Pin;
use std::rc::Rc;

/// The words in a frame's header.
pub(crate) const HEADER_WORDS: usize = 5;

/// The bytes in a word of the stack.
pub(crate) const WORD_BYTES: usize = std::mem::size_of::<TaggedValue>();

/// The bytes in a frame's header: `PRD/GC_PRD.md` §11.1's 40.
pub(crate) const FRAME_HEADER_BYTES: usize = HEADER_WORDS * WORD_BYTES;

// A header word's place below its frame's first register.
const RETURN: usize = 5;
const LINK: usize = 4;
const CODE: usize = 3;
const META: usize = 2;
const CLOSURE: usize = 1;

/// What a pc is below: it is 29 bits of `meta` (decision A3 on #782). A
/// code object has fewer instructions than this, checked where it is
/// loaded, so that the pc one past its last fits too.
pub(crate) const MAX_INSTRUCTIONS: usize = 1 << 29;

/// The pc's bits of a `meta` word, as a fixnum's payload.
const PC_MASK: u64 = (MAX_INSTRUCTIONS as u64) - 1;

/// Where the second field of a header word starts, in its payload: `nregs`
/// in `link` and `return_reg` in `meta`, bit 35 of the word.
const HIGH_SHIFT: u32 = 32;

/// The distance's bits of a `link` word, as a fixnum's payload: 32, in
/// bytes.
const DISTANCE_MASK: u64 = (1 << HIGH_SHIFT) - 1;

/// What compiled code (#1441) knows of a frame, in bytes from its header, and
/// of the words that a call writes there.
#[cfg(feature = "jit")]
pub(crate) mod compiled {
    use super::*;

    const fn at(field: usize) -> i32 {
        ((HEADER_WORDS - field) * WORD_BYTES) as i32
    }
    /// Where in compiled code the frame returns to, or 0. **Only compiled code
    /// that makes a call writes one**, so a frame that a runtime's function or
    /// the interpreter pushed has none: its return may be the end of a loop, a
    /// prompt or a handler, and is the interpreter's. Nor has a continuation's
    /// copy of a frame ([`forget_return`]).
    pub(crate) const RETURN: i32 = at(super::RETURN);
    pub(crate) const LINK: i32 = at(super::LINK);
    pub(crate) const CODE: i32 = at(super::CODE);
    pub(crate) const META: i32 = at(super::META);
    pub(crate) const CLOSURE: i32 = at(super::CLOSURE);

    /// A frame's `link`, but for the bytes of its registers, which are the
    /// word's high half. The header is `distance` bytes above the caller's.
    pub(crate) fn link(distance: i32) -> i64 {
        link_word_of_bytes(distance as usize, 0).raw() as i64
    }

    /// The `meta` of a callee at its start that returns into `return_reg`.
    pub(crate) fn meta(return_reg: Reg) -> i64 {
        meta_word(0, return_reg).raw() as i64
    }

    /// The low half of a caller's `meta`, which goes on at `pc`.
    pub(crate) fn meta_at(pc: usize) -> i64 {
        meta_word(pc, 0).raw() as i64
    }

    /// Have the frame of `copy`, a continuation's, whose registers start at
    /// word `base` return through the interpreter: what it returns to may be
    /// another frame than the one that called it.
    #[inline(always)]
    pub(crate) fn forget_return(copy: &[ValueSlot], base: usize) {
        copy[base - super::RETURN].set(TaggedValue::fixnum(0));
    }
}

/// A header word's payload: the bits above a fixnum's tag.
#[inline(always)]
fn payload(word: TaggedValue) -> u64 {
    word.raw() >> 3
}

/// A `link` word: the distance to the caller in words and the window's
/// registers. The flags are zero until stage 7 has one to set.
#[inline(always)]
fn link_word(distance: usize, num_regs: u16) -> TaggedValue {
    link_word_of_bytes(distance * WORD_BYTES, num_regs)
}

/// [`link_word`] of a distance in bytes.
#[inline(always)]
fn link_word_of_bytes(distance: usize, num_regs: u16) -> TaggedValue {
    TaggedValue::fixnum((distance as u64 | (num_regs as u64) << HIGH_SHIFT) as i64)
}

/// The distance a `link` word holds, in words.
#[inline(always)]
fn link_distance(link: TaggedValue) -> usize {
    link_bytes(link) / WORD_BYTES
}

/// The distance a `link` word holds, in bytes.
#[inline(always)]
fn link_bytes(link: TaggedValue) -> usize {
    (payload(link) & DISTANCE_MASK) as usize
}

/// The registers a `link` word counts.
#[inline(always)]
fn link_num_regs(link: TaggedValue) -> u16 {
    (payload(link) >> HIGH_SHIFT) as u16
}

/// A `meta` word.
#[inline(always)]
fn meta_word(pc: usize, return_reg: Reg) -> TaggedValue {
    debug_assert!(pc < MAX_INSTRUCTIONS);
    TaggedValue::fixnum((pc as u64 | (return_reg as u64) << HIGH_SHIFT) as i64)
}

/// `meta` with its pc replaced: the word's high half kept, and the low one
/// written, as the one 32-bit store decision A3 describes.
#[inline(always)]
fn meta_with_pc(meta: TaggedValue, pc: usize) -> TaggedValue {
    debug_assert!(pc < MAX_INSTRUCTIONS);
    TaggedValue::fixnum((((meta.raw() >> 35) << HIGH_SHIFT) | pc as u64) as i64)
}

/// The pc a `meta` word holds.
#[inline(always)]
fn meta_pc(meta: TaggedValue) -> usize {
    (payload(meta) & PC_MASK) as usize
}

/// The return register a `meta` word holds.
#[inline(always)]
fn meta_return_reg(meta: TaggedValue) -> Reg {
    (payload(meta) >> HIGH_SHIFT) as Reg
}

/// What [`FrameStack`]'s copy of the top frame's code word holds with no
/// frame: a word no descriptor is.
const NO_CODE: TaggedValue = TaggedValue::FALSE;

/// A write the stack's buffer has no room for: the live stack is at its
/// reservation's end. Nothing was written. The machine answers it as it
/// does a stack at its cap (`VmState::stack_exhausted`, #907).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NoRoom;

/// What holds a stack's words: the words themselves, as a slice, and the
/// few ways [`FrameStack`] changes how many there are. A stack built
/// beside the machine has a vector of its own size (a captured copy's,
/// until 4e.5). The live stack's is a reservation of
/// address space ([`Reserved`]), which never moves and does not grow.
pub trait Buffer: Deref<Target = [ValueSlot]> {
    /// Whether `more` words fit past the ones held. A buffer that grows
    /// makes the room and answers `true`. A reservation answers `false` at
    /// its end, and then nothing may be written.
    fn make_room(&mut self, more: usize) -> bool;

    /// The buffer's first word. Good for writing the words
    /// [`Self::make_room`] last allowed, which start at its length.
    fn as_mut_ptr(&mut self) -> *mut ValueSlot;

    /// Take the words below `len` as the buffer's.
    ///
    /// # Safety
    ///
    /// Each of them is written, and `len` is within the room
    /// [`Self::make_room`] last allowed.
    unsafe fn set_len(&mut self, len: usize);

    /// Drop the words from `len` up, if there are any.
    fn truncate(&mut self, len: usize);

    /// How many words the buffer holds without growing: all a reservation
    /// ever holds.
    fn capacity(&self) -> usize;
}

impl Buffer for Vec<ValueSlot> {
    #[inline(always)]
    fn make_room(&mut self, more: usize) -> bool {
        self.reserve(more);
        true
    }

    #[inline(always)]
    fn as_mut_ptr(&mut self) -> *mut ValueSlot {
        Vec::as_mut_ptr(self)
    }

    #[inline(always)]
    unsafe fn set_len(&mut self, len: usize) {
        // SAFETY: the caller's.
        unsafe { Vec::set_len(self, len) }
    }

    #[inline(always)]
    fn truncate(&mut self, len: usize) {
        Vec::truncate(self, len);
    }

    #[inline(always)]
    fn capacity(&self) -> usize {
        Vec::capacity(self)
    }
}

/// The live stack's buffer: a reservation of address space the size of the
/// stack's cap (#908's 7c, `PRD/GC_PRD.md` §11.1), with the words written
/// so far at its start.
///
/// **It never moves.** A frame's address holds from its push to its pop,
/// which is what JIT code, and a frame pointer in a register, need of it.
/// The reservation takes physical pages as they are first written, so a
/// stack costs what it has reached and not its cap.
///
/// **It does not grow.** Every write past the words held asks
/// [`Buffer::make_room`] first, and is refused at the reservation's end:
/// there is no guard page, and no write lands outside the mapping. The
/// reservation is the cap rounded up to a page, so the machine's own
/// checks against the cap (`VmState::check_stack_bytes`, and the poll at a
/// frame's entry) refuse first wherever they are asked, at the byte the cap
/// names. This check is what holds where they are not asked, or are wrong.
///
/// **It gives pages back** (#909, GC stage 4d.8). The stack may write up
/// to its *granted* end without asking, and a write past that takes a
/// path out of line, which grants more in steps of [`GRANT_WORDS`] up to
/// the reservation's end. So the granted end is a bound on how deep the
/// stack has been since it was last reset, kept at no cost to a push: the
/// compare a push makes is against it where it was against the
/// reservation's end. A collection is an observation
/// ([`Reserved::observe`]): the pages above what was granted since the
/// observation before go back to the system, and the grant is reset to
/// the stack's top. A recursion's pages therefore go at the second
/// collection after it returns, and a program that recurses as deep
/// between every two collections keeps them. The first [`KEPT_WORDS`]
/// never go.
pub(crate) struct Reserved {
    reservation: Reservation,
    /// How many words are written: every word below it is initialized.
    len: usize,
    /// The granted end, in words: what [`Buffer::make_room`] allows
    /// without asking further. At least `len`, at most the capacity, and
    /// a multiple of [`GRANT_WORDS`] or the capacity itself.
    granted: usize,
    /// The committed end, in words: the most `granted` has been since
    /// pages were last given back, and where they were given back from.
    /// No word at or above it has been written since. `(gc-stats)`'s
    /// `committed-stack-bytes` is this in bytes.
    committed: usize,
    /// Where the committed end is published for `(gc-stats)`: the heap's
    /// carrier, or nothing for a stack no machine owns, as a test's.
    account: Option<Pin<Rc<Carrier>>>,
}

/// The step the granted end moves in: 256 KiB of words. Small against a
/// recursion deep enough to matter, so the committed bytes read close to
/// what was written, and large against a frame, so the path out of line
/// is taken once in thousands of calls into new depth: a 10 M-frame
/// recursion, 0.96 GB, takes it some 3,700 times.
const GRANT_WORDS: usize = (256 << 10) / WORD_BYTES;

/// What an observation never gives back: the first MiB of words. A stack
/// that moves within it costs no call to the system at any collection,
/// and no page written again.
const KEPT_WORDS: usize = (1 << 20) / WORD_BYTES;

impl Reserved {
    /// A reservation for a stack of at most `cap` bytes, or of as much of
    /// that as the system gives, down to `floor` bytes
    /// (`Reservation::new`). [`Self::capacity`](Buffer::capacity) says
    /// what there is.
    ///
    /// # Panics
    ///
    /// Where the system refuses even the floor: there is then no address
    /// space for a stack at all.
    fn new(cap: usize, floor: usize) -> Self {
        let reservation = Reservation::new(cap, floor).unwrap_or_else(|error| {
            panic!("patina: no address space for a register stack of {floor} bytes: {error}")
        });
        Reserved {
            reservation,
            len: 0,
            granted: 0,
            committed: 0,
            account: None,
        }
    }

    /// Grant the stack room for `more` words past the ones held, where the
    /// reservation has it: the granted end moves up to the next step past
    /// them, or to the reservation's end. Answers `false`, with nothing
    /// changed, where the reservation has no such room.
    #[cold]
    #[inline(never)]
    fn grant(&mut self, more: usize) -> bool {
        let capacity = self.capacity();
        // `len` is at most the capacity, so the difference does not wrap.
        if capacity - self.len < more {
            return false;
        }
        // At most the capacity, which is a count of words in an address
        // space, so the rounding does not overflow.
        self.granted = (self.len + more)
            .next_multiple_of(GRANT_WORDS)
            .min(capacity);
        if self.granted > self.committed {
            self.committed = self.granted;
            self.publish();
        }
        self.publish_grant();
        true
    }

    /// An observation (#909): give back the pages above what the stack
    /// was granted since the observation before, and above the first
    /// [`KEPT_WORDS`], and start the next period at the stack's top.
    ///
    /// What was granted bounds how deep the stack has been, so the pages
    /// given back are ones it did not reach in a whole period between two
    /// observations: the hysteresis that keeps a program which recurses
    /// as deep in every period from paying for its pages each time. They
    /// are above the top, so they hold nothing. A page given back reads as
    /// zeros, as what [`Self::clear_unused`] wrote does.
    fn observe(&mut self) {
        let capacity = self.capacity();
        let keep = self.granted.max(KEPT_WORDS).min(capacity);
        if self.committed > keep {
            // The reservation is whole pages and `keep` a multiple of the
            // step or the capacity, so the range is whole pages wherever a
            // page divides 256 KiB. An error is the system's refusal, with
            // each page as it was or zero: the end stays where it was, and
            // the next observation asks again.
            let range = keep * WORD_BYTES..self.committed * WORD_BYTES;
            if self.reservation.decommit(range).is_ok() {
                self.committed = keep;
                self.publish();
            }
        }
        self.granted = self.len.next_multiple_of(GRANT_WORDS).min(capacity);
        self.publish_grant();
    }

    /// Write zero over every word past the last one held that may have been
    /// written since the last observation: up to the granted end, which nothing
    /// is written past.
    fn clear_unused(&mut self) {
        // SAFETY: granted words of the reservation, which are committed, past
        // the ones that `deref` lends. A word of zeros is a `ValueSlot`.
        unsafe {
            (self.first().add(self.len)).write_bytes(0, self.granted - self.len);
        }
    }

    /// Publish the committed end where `(gc-stats)` reads it.
    fn publish(&self) {
        if let Some(account) = &self.account {
            account.set_stack_committed(self.committed * WORD_BYTES);
        }
    }

    /// Have the poll word know the granted end.
    fn publish_grant(&self) {
        if let Some(account) = &self.account {
            account.set_stack_granted(self.first().addr() + self.granted * WORD_BYTES);
        }
    }

    /// The first word's address, which is the reservation's and never
    /// changes.
    #[inline(always)]
    fn first(&self) -> *mut ValueSlot {
        // A reservation is page-aligned, so the cast keeps a word's
        // alignment.
        self.reservation.base().as_ptr().cast()
    }

    /// The address past the last word written: the stack's top, which the
    /// frame-entry check compares with the poll word (§12).
    #[inline(always)]
    fn top_address(&self) -> usize {
        self.first() as usize + self.len * WORD_BYTES
    }
}

impl Deref for Reserved {
    type Target = [ValueSlot];

    #[inline(always)]
    fn deref(&self) -> &[ValueSlot] {
        // SAFETY: the reservation is this buffer's own, readable and
        // writable for its life and aligned to a page. The first `len`
        // words were written through `as_mut_ptr` before `set_len` took
        // them in, and `len` words are inside it (`make_room`). A word is
        // a `ValueSlot`, a cell, so a shared slice allows the writes the
        // stack makes through it.
        unsafe { std::slice::from_raw_parts(self.first(), self.len) }
    }
}

impl Buffer for Reserved {
    #[inline(always)]
    fn make_room(&mut self, more: usize) -> bool {
        // Against the granted end, which is at least `len`, so the
        // difference does not wrap: the one compare a push makes, and the
        // grant past it is out of line (`Reserved::grant`).
        self.granted - self.len >= more || self.grant(more)
    }

    #[inline(always)]
    fn as_mut_ptr(&mut self) -> *mut ValueSlot {
        self.first()
    }

    #[inline(always)]
    unsafe fn set_len(&mut self, len: usize) {
        debug_assert!(len <= self.granted, "a length past what was granted");
        self.len = len;
    }

    #[inline(always)]
    fn truncate(&mut self, len: usize) {
        // A word has no destructor: dropping the words is forgetting them.
        self.len = self.len.min(len);
    }

    #[inline(always)]
    fn capacity(&self) -> usize {
        self.reservation.size() / WORD_BYTES
    }
}

impl std::fmt::Debug for Reserved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reserved")
            .field("len", &self.len)
            .field("granted", &self.granted)
            .field("committed", &self.committed)
            .field("capacity", &self.capacity())
            .finish()
    }
}

/// Write the distance of the outermost frame in `copy`, a continuation's
/// copy of the frames above a prompt ([`FrameStack::words_to_copy`]), as a
/// bottom frame's.
pub(crate) fn make_bottom_frame(copy: &[ValueSlot]) {
    if let Some(link) = copy.get(HEADER_WORDS - LINK) {
        link.set(link_word(HEADER_WORDS, link_num_regs(link.get())));
    }
}

/// Whether the outermost frame in `copy`, a continuation's copy of a whole
/// stack, has a bottom frame's distance, as the stack's bottom frame had: a
/// full capture writes none.
pub(crate) fn starts_at_a_bottom_frame(copy: &[ValueSlot]) -> bool {
    copy.get(HEADER_WORDS - LINK).is_none_or(|link| {
        link.get().raw() == link_word(HEADER_WORDS, link_num_regs(link.get())).raw()
    })
}

/// Put a copy of `words`, a continuation's copy of a stack in the heap
/// (#945), on the end of `buffer`, as one run of stores, or refuse where
/// they do not fit. `<[T]>::to_vec` and `extend_from_slice` clone a slice
/// of slots an element at a time under a guard, which costs a capture
/// several instructions a word.
#[inline(always)]
fn extend_words<B: Buffer>(buffer: &mut B, words: VectorElements<'_>) -> Result<(), NoRoom> {
    // Through `black_box`, so that LLVM steps an address that is the run's
    // own: knowing it as an offset into the object, it keeps the offset in
    // the loop and adds an instruction to its six for eight words, 10% of a
    // re-entry 1,000 frames deep (reenter1000, 2026-12-23; the capture
    // targets judge instructions, #945). It is a hint: a toolchain bump can
    // undo it, which reenter1000 would show. Read from a plain slice, which
    // LLVM knows nothing writes, the loop became a `memmove`: 30,600
    // instructions a re-entry to the loop's 17,100, but 6,500 cycles to its
    // 10,300 (2026-11-30). Which to keep is the owner's question on #945.
    let words = std::hint::black_box(words);
    if !buffer.make_room(words.len()) {
        return Err(NoRoom);
    }
    let len = buffer.len();
    // SAFETY: `make_room` allowed `words.len()` words past `len`, and each
    // is written before `set_len` takes it in.
    unsafe {
        let at = buffer.as_mut_ptr().add(len);
        for i in 0..words.len() {
            at.add(i).write(ValueSlot::new(words.at(i)));
        }
        buffer.set_len(len + words.len());
    }
    Ok(())
}

/// A copy of `words`, in a buffer of its size.
fn copy_words(words: &[ValueSlot]) -> Vec<ValueSlot> {
    let mut copy = Vec::with_capacity(words.len());
    copy.extend(words.iter().map(ValueSlot::clone));
    copy
}

/// A stack of frames: see the module's comment. A stack built beside the
/// machine (an abort's landing, a test's) has its words in a vector of its
/// own, which is what the plain name means. The live stack's are in a
/// reservation ([`LiveStack`]). A captured continuation holds no
/// `FrameStack` since 4e.5: its frames are words in its heap object's
/// payload, which the marker traces (#945).
///
/// Its trace (derived, #686) is a vector-backed stack's: every word a slot,
/// which reports the code words, the closures and the registers and passes
/// over the fixnums. The live stack's is not this: a
/// collection walks its frames under their maps (`gc_roots::trace_frames`,
/// #906), and `ExecutionState` skips the field.
#[derive(Debug, Trace)]
pub struct FrameStack<B = Vec<ValueSlot>> {
    /// The headers and the registers, bottom first.
    words: B,
    /// The index in `words` of the top frame's first register, or 0 with
    /// no frame.
    #[trace(skip, reason = "a word index")]
    base: usize,
    /// The top frame's pc: the index of the next instruction it runs. Its
    /// header's copy is written when a frame is pushed above it.
    #[trace(skip, reason = "an instruction index")]
    pc: usize,
    /// A copy of the top frame's code word, its descriptor, or [`NO_CODE`]
    /// with no frame: what the dispatch loop compares the descriptor it
    /// caches with (#942, decision D3 on #782), and a push the code it is
    /// given. A copy of a traced word, which the walk of the frames puts
    /// back after it reports the word, so that a collector that moves the
    /// descriptor leaves no stale copy ([`Self::reload_top_code`]).
    #[trace(
        skip,
        reason = "a copy of the top frame's code word, which `words` holds and the trace reports"
    )]
    top_code: Cell<TaggedValue>,
}

impl<B: Default> Default for FrameStack<B> {
    fn default() -> Self {
        FrameStack {
            words: B::default(),
            base: 0,
            pc: 0,
            top_code: Cell::new(NO_CODE),
        }
    }
}

/// The machine's own stack: its words in a reservation the size of its
/// cap, which never moves (#908's 7c).
pub(crate) type LiveStack = FrameStack<Reserved>;

impl LiveStack {
    /// An empty stack of at most `cap` bytes, in a reservation of that
    /// size, or of as much of it as the system gives, down to `floor`
    /// bytes. [`Self::capacity_bytes`] says what there is.
    pub(crate) fn reserved(cap: usize, floor: usize) -> Self {
        FrameStack {
            words: Reserved::new(cap, floor),
            base: 0,
            pc: 0,
            top_code: Cell::new(NO_CODE),
        }
    }

    /// [`Self::reserved`], with the committed bytes published on
    /// `account` for `(gc-stats)`'s `committed-stack-bytes` (#909): the
    /// machine's own stack, which hands over its heap's carrier.
    pub(crate) fn reserved_on(cap: usize, floor: usize, account: Pin<Rc<Carrier>>) -> Self {
        let mut stack = Self::reserved(cap, floor);
        stack.words.account = Some(account);
        stack.words.publish();
        stack.words.publish_grant();
        stack
    }

    /// An observation, which a collection is (#909): the stack's pages
    /// above what it has reached since the observation before go back to
    /// the system, the first MiB excepted ([`Reserved::observe`]).
    ///
    /// And every word past its top is cleared, since the collection may have
    /// freed what one names, and a call does not write the whole window it
    /// takes there (`fill_unwritten`, D5 (c) of `PRD/JIT_PRD.md`). It costs
    /// about 1 µs, and after a deep recursion 4.5 µs for each MiB it wrote.
    pub(crate) fn observe(&mut self) {
        self.words.clear_unused();
        self.words.observe();
    }

    /// The bytes of the reservation that are committed: what the stack
    /// has been granted room to write and has not given back.
    #[cfg(test)]
    pub(crate) fn committed_bytes(&self) -> usize {
        self.words.committed * WORD_BYTES
    }

    /// The bytes the reservation holds: the most the stack can.
    pub(crate) fn capacity_bytes(&self) -> usize {
        self.words.capacity() * WORD_BYTES
    }

    /// The address of the stack's first word, which never changes: what a
    /// limit in bytes is counted from to make the poll word's address.
    #[inline(always)]
    pub(crate) fn base_address(&self) -> usize {
        self.words.first() as usize
    }

    /// The address of the stack's top: what the frame-entry check compares
    /// with the poll word (`PRD/GC_PRD.md` §12).
    #[inline(always)]
    pub(crate) fn top_address(&self) -> usize {
        self.words.top_address()
    }
}

/// The live stack's top frame as addresses (#1422): what the dispatch loop
/// keeps in local variables while it runs bytecode, in place of the word
/// indices [`LiveStack`] keeps. The buffer never moves, so an address holds
/// as long as the frame does.
///
/// A copy, and the stack knows nothing of what is done with it: frames that
/// [`Self::push`] and [`Self::caller`] make and leave are the stack's only
/// once [`LiveStack::take_top`] has them. So each method that reads or writes
/// a word is `unsafe`, with one contract, that the `Top` is **current**: it is
/// the one `lend_top` answered or the last one made from that, and nothing
/// else has pushed, popped or cut the stack since.
#[derive(Clone, Copy)]
pub(crate) struct Top {
    /// The frame's first register.
    regs: *const ValueSlot,
    /// The end of its window, which is the stack's.
    end: *const ValueSlot,
    /// The end of the room the stack was granted ([`Reserved::granted`]):
    /// what a push past it takes is granted out of line, through the stack.
    granted: *const ValueSlot,
}

impl LiveStack {
    /// The top frame's addresses and its pc. Panics with no frame.
    #[inline(always)]
    pub(crate) fn lend_top(&self) -> (Top, usize) {
        assert!(self.base != 0, "no active frame");
        let top = Top {
            regs: self.address_of(self.base * WORD_BYTES),
            end: self.address_of(self.words.len * WORD_BYTES),
            granted: self.address_of(self.words.granted * WORD_BYTES),
        };
        (top, self.pc)
    }

    /// Take the stack to be what `top` says it is, with that frame at `pc`
    /// running `code`.
    ///
    /// # Safety
    ///
    /// `top` is current ([`Top`]), and every register of the frames pushed
    /// since it was lent has been written.
    #[inline(always)]
    pub(crate) unsafe fn take_top(&mut self, top: Top, pc: usize, code: TaggedValue) {
        let index = |at: *const ValueSlot| (at.addr() - self.base_address()) / WORD_BYTES;
        let (base, len) = (index(top.regs), index(top.end));
        debug_assert!(HEADER_WORDS <= base && base <= len && len <= self.words.granted);
        self.base = base;
        self.words.len = len;
        self.pc = pc;
        self.top_code.set(code);
        debug_assert_eq!(self.header(base, CODE).get().raw(), code.raw());
        debug_assert_eq!(self.top_end(), len);
    }

    /// The address `bytes` above the stack's first word.
    #[inline(always)]
    pub(crate) fn address_of(&self, bytes: usize) -> *const ValueSlot {
        self.words.first().cast_const().wrapping_byte_add(bytes)
    }
}

impl Top {
    /// How many registers the frame has.
    #[inline(always)]
    pub(crate) fn num_regs(self) -> usize {
        (self.end.addr() - self.regs.addr()) / WORD_BYTES
    }

    /// The address of the frame's header: the stack's top once it returns.
    #[inline(always)]
    pub(crate) fn header_address(self) -> *const ValueSlot {
        self.regs.wrapping_sub(HEADER_WORDS)
    }

    /// The stack's top.
    #[inline(always)]
    pub(crate) fn end_address(self) -> *const ValueSlot {
        self.end
    }

    /// Register `reg`.
    ///
    /// # Safety
    ///
    /// The top is current, and `reg` is one of the frame's registers.
    #[inline(always)]
    pub(crate) unsafe fn reg<'a>(self, reg: Reg) -> &'a ValueSlot {
        // SAFETY: a word of the frame's window, by the contract, which is in
        // the reservation and initialized; and a cell, so that a shared
        // reference allows the stack's writes.
        unsafe { &*self.regs.add(reg as usize) }
    }

    /// Header word `field`, as [`FrameStack::header`] counts them.
    ///
    /// # Safety
    ///
    /// The top is current, or the frame's header is being written (`push`).
    #[inline(always)]
    unsafe fn header<'a>(self, field: usize) -> &'a ValueSlot {
        // SAFETY: every frame has its header right below its registers, and a
        // word of the reservation is readable before anything is written there:
        // it is a fresh page's zero, or what an earlier frame left.
        unsafe { &*self.regs.sub(field) }
    }

    /// The top once compiled code has run on it: the frame whose header is at
    /// `header`.
    ///
    /// # Safety
    ///
    /// [`Self::at`]'s, of what the stack was granted when this one was made.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(crate) unsafe fn moved_to(self, header: *const ValueSlot) -> Top {
        // SAFETY: the caller's.
        unsafe { Self::at(header, self.granted) }
    }

    /// The top whose header is at `header`, of a stack that was granted the
    /// room up to `granted`.
    ///
    /// # Safety
    ///
    /// The header is a frame's, whose window ends the stack, below the granted
    /// end.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(crate) unsafe fn at(header: *const ValueSlot, granted: *const ValueSlot) -> Top {
        let regs = header.wrapping_add(HEADER_WORDS);
        // SAFETY: a word of the header, by the contract.
        let link = unsafe { &*regs.sub(LINK) }.get();
        Top {
            regs,
            end: regs.wrapping_add(link_num_regs(link) as usize),
            granted,
        }
    }

    /// Have the frame return to `address` in compiled code ([`compiled::RETURN`]).
    ///
    /// # Safety
    ///
    /// The top is current, and compiled code makes the call it is for.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(crate) unsafe fn return_to(self, address: usize) {
        // SAFETY: the caller's; an address is 8-aligned, as a fixnum is.
        unsafe { self.header(RETURN) }.set(TaggedValue::fixnum(address as i64 >> 3));
    }

    /// Where in compiled code the frame returns to, or 0
    /// ([`compiled::RETURN`]).
    ///
    /// # Safety
    ///
    /// The top is current.
    #[cfg(feature = "jit")]
    #[inline(always)]
    pub(crate) unsafe fn return_address(self) -> usize {
        // SAFETY: the caller's.
        unsafe { self.header(RETURN) }.get().raw() as usize
    }

    /// The closure the frame runs.
    ///
    /// # Safety
    ///
    /// The top is current.
    #[inline(always)]
    pub(crate) unsafe fn closure(self) -> TaggedValue {
        // SAFETY: the caller's.
        unsafe { self.header(CLOSURE) }.get()
    }

    /// The descriptor of the code the frame runs and, where a frame was
    /// pushed above it, the pc it goes on from.
    ///
    /// # Safety
    ///
    /// The top is current.
    #[inline(always)]
    pub(crate) unsafe fn code_and_pc(self) -> (TaggedValue, usize) {
        // SAFETY: the caller's.
        let (code, meta) = unsafe { (self.header(CODE), self.header(META)) };
        (code.get(), meta_pc(meta.get()))
    }

    /// Push a frame of `num_regs` registers for `code` and `closure` above
    /// this one, which goes on from `pc`: [`FrameStack::push`], but for the
    /// registers. The caller writes the arguments', and in a check build the
    /// rest (`fill_unwritten`). `None`, with nothing written, where the stack was
    /// not granted the room.
    ///
    /// # Safety
    ///
    /// The top is current. The one answered is, and this one no longer. No word
    /// the stack holds past its top names a freed object.
    #[inline(always)]
    pub(crate) unsafe fn push(
        self,
        pc: usize,
        code: TaggedValue,
        closure: TaggedValue,
        return_reg: Reg,
        num_regs: u16,
    ) -> Option<Top> {
        let regs = self.end.wrapping_add(HEADER_WORDS);
        let frame = Top {
            regs,
            end: regs.wrapping_add(num_regs as usize),
            granted: self.granted,
        };
        if frame.end > frame.granted {
            return None;
        }
        // SAFETY: this frame's header, by the contract; and the new one's,
        // inside the room the stack was granted, checked above.
        unsafe {
            let meta = self.header(META);
            meta.set(meta_with_pc(meta.get(), pc));
            let distance = regs.addr() - self.regs.addr();
            frame.header(RETURN).set(TaggedValue::fixnum(0));
            frame
                .header(LINK)
                .set(link_word_of_bytes(distance, num_regs));
            frame.header(CODE).set(code);
            frame.header(META).set(meta_word(0, return_reg));
            frame.header(CLOSURE).set(closure);
        }
        Some(frame)
    }

    /// The frame this one returns to, and the register of it that takes the
    /// value, which is past every register where the call asked for none.
    ///
    /// # Safety
    ///
    /// The top is current, and its frame is not the stack's first. The one
    /// answered is current once this one's frame counts as popped.
    #[inline(always)]
    pub(crate) unsafe fn caller(self) -> (Top, Reg) {
        // SAFETY: this frame's header, by the contract.
        let (link, meta) = unsafe { (self.header(LINK).get(), self.header(META).get()) };
        let caller = Top {
            regs: self.regs.wrapping_byte_sub(link_bytes(link)),
            end: self.header_address(),
            granted: self.granted,
        };
        (caller, meta_return_reg(meta))
    }

    /// Give the frame to `code` and `closure`, with `num_regs` registers, any
    /// it grows by holding `fill`: [`FrameStack::replace_top`]. Answers
    /// `false`, with nothing written, where the stack was not granted the room.
    ///
    /// # Safety
    ///
    /// The top is current, and stays so.
    #[inline(always)]
    pub(crate) unsafe fn replace(
        &mut self,
        code: TaggedValue,
        closure: TaggedValue,
        num_regs: u16,
        fill: TaggedValue,
    ) -> bool {
        let end = self.regs.wrapping_add(num_regs as usize);
        if end != self.end {
            if end > self.granted {
                return false;
            }
            // SAFETY: the words from the window's end to its new one, inside
            // the room the stack was granted; and the frame's header.
            unsafe {
                let mut at = self.end;
                while at < end {
                    (*at).set(fill);
                    at = at.add(1);
                }
                let link = self.header(LINK);
                link.set(link_word_of_bytes(link_bytes(link.get()), num_regs));
            }
            self.end = end;
        }
        // SAFETY: the frame's header, by the contract.
        unsafe {
            self.header(CODE).set(code);
            self.header(CLOSURE).set(closure);
        }
        true
    }

    /// Give the frame to another closure of the code it runs.
    ///
    /// # Safety
    ///
    /// The top is current.
    #[inline(always)]
    pub(crate) unsafe fn restart(self, closure: TaggedValue) {
        // SAFETY: the caller's.
        unsafe { self.header(CLOSURE) }.set(closure);
    }
}

/// A copy of a captured copy.
impl Clone for FrameStack {
    fn clone(&self) -> Self {
        self.copy()
    }
}

impl<B: Buffer> FrameStack<B> {
    // ── Copying whole ───────────────────────────────────────────────────

    /// A capture's copy: the words as one run of stores, in a buffer of
    /// their size.
    pub(crate) fn copy(&self) -> FrameStack {
        FrameStack {
            words: copy_words(&self.words),
            base: self.base,
            pc: self.pc,
            top_code: Cell::new(self.top_code.get()),
        }
    }

    /// Make this stack a copy of `source`, a continuation's copy in the
    /// heap (#945), in the buffer it has: a continuation's arrival. The
    /// copy's top frame keeps its pc in its header ([`Self::words_to_copy`]),
    /// which becomes this stack's. Refused, with the stack as it was, where
    /// the buffer cannot hold `source`'s words.
    pub(crate) fn copy_from_words(&mut self, source: StackCopy<'_>) -> Result<(), NoRoom> {
        // Room for what the source holds beyond what is here, asked before
        // anything goes, so that a refusal leaves the stack whole.
        let more = source.words.len().saturating_sub(self.words.len());
        if !self.words.make_room(more) {
            return Err(NoRoom);
        }
        self.words.truncate(0);
        extend_words(&mut self.words, source.words)?;
        self.base = source.base;
        self.load_top();
        Ok(())
    }

    /// A continuation's copy of the frames at and above `bytes`, as a stack
    /// of its own: the words to copy into its payload (#945), every frame's
    /// for 0, as a full capture takes, or those above a prompt's depth, as a
    /// delimited one does, and the copy's base, the index of its top
    /// frame's first register counted from where the copy starts, or 0 for
    /// an empty copy, which has no word. The heap copies them straight into
    /// the object (5d.6, #1056).
    ///
    /// The copy's outermost frame becomes its bottom one, which it was
    /// already in a copy of every frame, and otherwise once
    /// [`make_bottom_frame`] has written its distance as a bottom frame's,
    /// so that the copy is walked like any stack; [`Self::append_words`]
    /// writes the distance to the caller it is given. The top frame's pc
    /// goes into its header first, where the copy keeps it: a copy has no
    /// field beside its words.
    pub(crate) fn words_to_copy(&self, bytes: usize) -> (&[ValueSlot], usize) {
        let cut = (bytes / WORD_BYTES).min(self.words.len());
        // The walk down to `cut` checks it and answers nothing the copy
        // uses, so only a debug build makes it: a release build kept the
        // loop, which may panic and is not known to end, and a full capture
        // 1,000 frames deep paid a chain of dependent loads for it, 8
        // instructions and 15 to 20 cycles a frame (#945; 4e.4's full
        // capture made no walk).
        if cfg!(debug_assertions) {
            self.debug_assert_boundary(cut, self.frames_from(cut));
        }
        if cut == self.words.len() {
            return (&[], 0);
        }
        self.spill_pc();
        (&self.words[cut..], self.base - cut)
    }

    /// How many words [`Self::words_to_copy`] answers for `bytes`.
    pub(crate) fn words_above(&self, bytes: usize) -> usize {
        self.words.len() - (bytes / WORD_BYTES).min(self.words.len())
    }

    // ── Reading ─────────────────────────────────────────────────────────

    /// Every word, headers and registers, bottom first.
    #[inline(always)]
    pub(crate) fn words(&self) -> &[ValueSlot] {
        &self.words
    }

    /// How many frames the stack holds, by a walk of them: the stack keeps
    /// no count of its frames. What the census and the
    /// step tracer report; nothing else in the machine reads it, and a
    /// build with no census never asks ([`Self::census_shape`]).
    pub(crate) fn frame_count(&self) -> usize {
        self.frames().count()
    }

    /// The frames and the registers the stack holds, for the census's
    /// hooks, and `(0, 0)` in a build without the census: the count is a
    /// walk of the frames, which a capture or a collection of a deep stack
    /// must not pay for a number nothing reads (measured 2026-11-24: on a
    /// stack 1,000,000 frames deep, eleven collections' walks took three
    /// times the program's own cycles).
    #[inline(always)]
    pub(crate) fn census_shape(&self) -> (usize, usize) {
        if patina_core::census::GC_CENSUS {
            (self.frame_count(), self.register_count())
        } else {
            (0, 0)
        }
    }

    #[inline(always)]
    pub(crate) fn is_empty(&self) -> bool {
        self.base == 0
    }

    /// The registers the stack holds: its words less its headers.
    pub(crate) fn register_count(&self) -> usize {
        self.words.len() - self.frame_count() * HEADER_WORDS
    }

    /// What the stack holds in bytes: the stack's top, as an offset from
    /// its base.
    #[inline(always)]
    pub(crate) fn bytes(&self) -> usize {
        self.words.len() * WORD_BYTES
    }

    /// The index of the top frame's first register, or 0 with no frame.
    #[inline(always)]
    pub(crate) fn base(&self) -> usize {
        self.base
    }

    /// The offset in bytes at which the top frame's header starts, or 0
    /// with no frame: the stack's top before that frame was pushed.
    #[inline(always)]
    pub(crate) fn top_frame_bytes(&self) -> usize {
        self.base.saturating_sub(HEADER_WORDS) * WORD_BYTES
    }

    /// The top frame's next pc.
    #[cfg(test)]
    pub(crate) fn pc(&self) -> usize {
        self.pc
    }

    /// The header word `field` words below the first register at `base`.
    #[inline(always)]
    fn header(&self, base: usize, field: usize) -> &ValueSlot {
        &self.words[base - field]
    }

    /// The top frame's closure word.
    #[cfg(test)]
    pub(crate) fn top_closure(&self) -> Option<TaggedValue> {
        (self.base != 0).then(|| self.header(self.base, CLOSURE).get())
    }

    /// The top frame's code word, its descriptor, or [`NO_CODE`] with no
    /// frame, which no descriptor is: what the dispatch loop compares with
    /// the descriptor it caches, with no test of whether a frame is there.
    #[inline(always)]
    pub(crate) fn top_code_word(&self) -> TaggedValue {
        self.top_code.get()
    }

    /// Take the copy of the top frame's code word from its header again:
    /// after a collection's walk has reported the word, which a moving
    /// collector rewrites (#942).
    #[inline(always)]
    pub(crate) fn reload_top_code(&self) {
        if self.base != 0 {
            self.top_code.set(self.header(self.base, CODE).get());
        }
    }

    /// The top frame's window size.
    #[inline(always)]
    fn top_num_regs(&self) -> u16 {
        link_num_regs(self.header(self.base, LINK).get())
    }

    /// Where the top frame's window ends, or 0 with no frame.
    #[inline(always)]
    pub(crate) fn top_end(&self) -> usize {
        if self.base == 0 {
            0
        } else {
            self.base + self.top_num_regs() as usize
        }
    }

    /// The first register of the frame below the top one, if there are
    /// two.
    #[inline(always)]
    pub(crate) fn caller_base(&self) -> Option<usize> {
        if self.base == 0 {
            return None;
        }
        // The bottom frame's distance is its own base.
        let caller = self.base - link_distance(self.header(self.base, LINK).get());
        (caller != 0).then_some(caller)
    }

    /// The stack's bytes below the top frame's header: its depth once the
    /// top frame is popped.
    pub(crate) fn bytes_below_top(&self) -> usize {
        self.base.saturating_sub(HEADER_WORDS) * WORD_BYTES
    }

    /// The top frame, as a view.
    pub(crate) fn top(&self) -> Option<CallFrame<'_>> {
        self.frames().next()
    }

    /// The frames, top first, each as a view of its header.
    pub(crate) fn frames(&self) -> Frames<'_> {
        Frames {
            words: &self.words,
            top: self.base,
            pc: self.pc,
            base: self.base,
        }
    }

    // ── The dispatch loop's ─────────────────────────────────────────────

    #[inline(always)]
    pub(crate) fn set_pc(&mut self, pc: usize) {
        self.pc = pc;
    }

    // ── Pushing and popping ─────────────────────────────────────────────

    /// Write the top frame's pc into its header, where the frame about to
    /// be pushed above it, or a copy cut below it, leaves it to be read.
    #[inline(always)]
    fn spill_pc(&self) {
        if let Some(meta) = self.words.get(self.base.wrapping_sub(META)) {
            meta.set(meta_with_pc(meta.get(), self.pc));
        }
    }

    /// Take the top frame's pc and its code word from its header: after a
    /// pop or a cut. With no frame, 0 and [`NO_CODE`].
    #[inline(always)]
    fn load_top(&mut self) {
        let base = self.base;
        // One range check for the header's words; with no frame the range
        // starts below zero, and there is no such slice.
        match self.words.get(base.wrapping_sub(HEADER_WORDS)..base) {
            Some(header) => {
                self.pc = meta_pc(header[HEADER_WORDS - META].get());
                self.top_code.set(header[HEADER_WORDS - CODE].get());
            }
            None => {
                self.pc = 0;
                self.top_code.set(NO_CODE);
            }
        }
    }

    /// Push a frame of `num_regs` registers, each holding `fill`, at pc 0.
    /// Answers the index of its first register.
    #[inline(always)]
    pub(crate) fn push(
        &mut self,
        code: CodeRef,
        closure: TaggedValue,
        return_reg: Reg,
        num_regs: u16,
        fill: TaggedValue,
    ) -> Result<usize, NoRoom> {
        // The header's five words, then the window, written straight into
        // the buffer's spare room: the buffer is asked for room once, and
        // no word is written twice. `Vec`'s own `extend` and `resize` each
        // ask again, and cost a call a dozen instructions more (measured
        // 2026-11-24, on `fib`). The live stack's buffer refuses at its
        // reservation's end, before anything is written.
        let num_regs = num_regs as usize;
        let len = self.words.len();
        let total = HEADER_WORDS + num_regs;
        if !self.words.make_room(total) {
            return Err(NoRoom);
        }
        self.spill_pc();
        let base = len + HEADER_WORDS;
        let header = [
            TaggedValue::fixnum(0),
            link_word(base - self.base, num_regs as u16),
            code.desc,
            meta_word(0, return_reg),
            closure,
        ];
        // SAFETY: `make_room` allowed `total` words past `len`, so every
        // write below is inside the buffer and past the initialized
        // words. All `total` are written before `set_len` takes them in,
        // and a `ValueSlot` has no destructor to run on what the
        // spare room held.
        unsafe {
            let at = self.words.as_mut_ptr().add(len);
            for (i, word) in header.into_iter().enumerate() {
                at.add(i).write(ValueSlot::new(word));
            }
            for i in 0..num_regs {
                at.add(HEADER_WORDS + i).write(ValueSlot::new(fill));
            }
            self.words.set_len(len + total);
        }
        self.top_code.set(code.desc);
        self.base = base;
        self.pc = 0;
        Ok(base)
    }

    /// Pop the top frame with its window, and answer its `return_reg`. The
    /// pop drops nothing and calls nothing. Panics with no frame.
    #[inline(always)]
    pub(crate) fn pop(&mut self) -> Reg {
        let base = self.base;
        // One range check for the header's words; with no frame the range
        // starts below zero, and the slice refuses it.
        let header = &self.words[base.wrapping_sub(HEADER_WORDS)..base];
        let link = header[HEADER_WORDS - LINK].get();
        let return_reg = meta_return_reg(header[HEADER_WORDS - META].get());
        self.words.truncate(base - HEADER_WORDS);
        self.base = base - link_distance(link);
        // The caller's pc, and its code word: both from its header.
        self.load_top();
        return_reg
    }

    /// Give the top frame to `code` at pc 0, running `closure`: a tail
    /// call's replacement, in the window as it stands, which then has the
    /// code's registers and no more: it grows by registers that hold `fill`,
    /// or gives those it has too many back (#1410), so that a frame's size,
    /// and what a capture copies of it, is its own code's and not that of the
    /// largest it has run. The code is not the frame's own: a tail call to that
    /// is [`Self::restart_top`]. Refused, with the frame as it was, where
    /// the buffer has no room for a window that must grow.
    #[inline(always)]
    pub(crate) fn replace_top(
        &mut self,
        code: CodeRef,
        closure: TaggedValue,
        fill: TaggedValue,
    ) -> Result<(), NoRoom> {
        let base = self.base;
        debug_assert_ne!(
            code.desc.raw(),
            self.top_code.get().raw(),
            "a tail call to the frame's own code"
        );
        // One range check for the header's words; with no frame the range
        // starts below zero, and the slice refuses it.
        let header = &self.words[base.wrapping_sub(HEADER_WORDS)..base];
        let link = header[HEADER_WORDS - LINK].get();
        let held = link_num_regs(link);
        if code.num_regs > held {
            return self.replace_top_grown(code, closure, fill);
        }
        header[HEADER_WORDS - CODE].set(code.desc);
        header[HEADER_WORDS - CLOSURE].set(closure);
        if code.num_regs < held {
            header[HEADER_WORDS - LINK].set(link_word(link_distance(link), code.num_regs));
            self.words.truncate(base + code.num_regs as usize);
        }
        self.top_code.set(code.desc);
        self.pc = 0;
        Ok(())
    }

    /// [`Self::replace_top`] for code with more registers than the window
    /// has: the window grows first, so that a refusal leaves the frame as
    /// it was, and the header is found again, since a buffer that grows
    /// may have moved it.
    #[inline(never)]
    fn replace_top_grown(
        &mut self,
        code: CodeRef,
        closure: TaggedValue,
        fill: TaggedValue,
    ) -> Result<(), NoRoom> {
        let base = self.base;
        if !self.grow_top_window(base + code.num_regs as usize, fill) {
            return Err(NoRoom);
        }
        let header = &self.words[base - HEADER_WORDS..base];
        let link = header[HEADER_WORDS - LINK].get();
        header[HEADER_WORDS - LINK].set(link_word(link_distance(link), code.num_regs));
        header[HEADER_WORDS - CODE].set(code.desc);
        header[HEADER_WORDS - CLOSURE].set(closure);
        self.top_code.set(code.desc);
        self.pc = 0;
        Ok(())
    }

    /// Grow the top frame's window, which ends the buffer, to end at word
    /// `end`, the new registers holding `fill`. Answers `false`, with
    /// nothing written, where the buffer has no room.
    fn grow_top_window(&mut self, end: usize, fill: TaggedValue) -> bool {
        let len = self.words.len();
        if !self.words.make_room(end - len) {
            return false;
        }
        // SAFETY: `make_room` allowed the words from `len` to `end`, and
        // each is written before `set_len` takes it in.
        unsafe {
            let at = self.words.as_mut_ptr();
            for i in len..end {
                at.add(i).write(ValueSlot::new(fill));
            }
            self.words.set_len(end);
        }
        true
    }

    /// Start the top frame again at pc 0 in its own code, running `closure`.
    #[inline(always)]
    pub(crate) fn restart_top(&mut self, closure: TaggedValue) {
        self.header(self.base, CLOSURE).set(closure);
        self.pc = 0;
    }

    /// Start the top frame at pc 0 in `code`, its closure and its window
    /// as they stand: a stub's next round, which may be in the code it is
    /// in.
    pub(crate) fn recode_top(&mut self, code: CodeRef) {
        self.pc = 0;
        self.header(self.base, CODE).set(code.desc);
        self.top_code.set(code.desc);
    }

    /// Set the register of its caller that the top frame returns into.
    pub(crate) fn set_top_return_reg(&mut self, return_reg: Reg) {
        self.set_return_reg_of(self.base, return_reg);
    }

    /// [`Self::set_top_return_reg`], of the frame whose registers start at
    /// `base`. It returns through the interpreter: compiled code that it was
    /// called from goes by the register that the call named.
    fn set_return_reg_of(&mut self, base: usize, return_reg: Reg) {
        let meta = self.header(base, META);
        meta.set(meta_word(meta_pc(meta.get()), return_reg));
        self.header(base, RETURN).set(TaggedValue::fixnum(0));
    }

    // ── Cutting, copying and appending ──────────────────────────────────

    /// The index of the first register of the topmost frame whose header
    /// starts below word `cut`, or 0 if none does. A walk down from the
    /// top: what a cut or a copy at `cut` is about to drop or take, frame by
    /// frame.
    fn frames_from(&self, cut: usize) -> usize {
        let mut base = self.base;
        while base != 0 && base - HEADER_WORDS >= cut {
            base -= link_distance(self.header(base, LINK).get());
        }
        base
    }

    /// Assert, in a debug build, that word `cut` is where a frame's window
    /// ends, given the frame below it: a depth names a place between two
    /// frames, never the middle of one.
    fn debug_assert_boundary(&self, cut: usize, below: usize) {
        debug_assert_eq!(
            cut,
            if below == 0 {
                0
            } else {
                below + link_num_regs(self.header(below, LINK).get()) as usize
            },
            "a depth that falls inside a frame"
        );
    }

    /// Cut the stack back to `bytes`, dropping every frame above.
    pub(crate) fn truncate(&mut self, bytes: usize) {
        let cut = bytes / WORD_BYTES;
        if cut >= self.words.len() {
            return;
        }
        let base = self.frames_from(cut);
        self.debug_assert_boundary(cut, base);
        self.words.truncate(cut);
        self.base = base;
        self.load_top();
    }

    /// A copy of the frames below `bytes`: the stack as a cut to there
    /// would leave it.
    pub(crate) fn below(&self, bytes: usize) -> FrameStack {
        let cut = (bytes / WORD_BYTES).min(self.words.len());
        self.spill_pc();
        let base = self.frames_from(cut);
        self.debug_assert_boundary(cut, base);
        let mut copy = FrameStack {
            words: copy_words(&self.words[..cut]),
            base,
            pc: 0,
            top_code: Cell::new(NO_CODE),
        };
        copy.load_top();
        copy
    }

    /// A copy of the frames at and above `bytes`, as a stack of its own:
    /// what a delimited capture took until its copy went into its object's
    /// words (#945, [`Self::words_to_copy`]), for the tests. Its outermost
    /// frame becomes the copy's bottom one.
    ///
    /// One capture takes it still, to write in the copy before the object
    /// is made (`control::hold_raises_to_region`, #1201).
    pub(crate) fn above(&self, bytes: usize) -> FrameStack {
        let cut = (bytes / WORD_BYTES).min(self.words.len());
        let below = self.frames_from(cut);
        self.debug_assert_boundary(cut, below);
        if cut == self.words.len() {
            return FrameStack::default();
        }
        let words = copy_words(&self.words[cut..]);
        let link = &words[HEADER_WORDS - LINK];
        link.set(link_word(HEADER_WORDS, link_num_regs(link.get())));
        FrameStack {
            words,
            base: self.base - cut,
            pc: self.pc,
            top_code: Cell::new(self.top_code.get()),
        }
    }

    /// Put `captured`'s frames, a delimited continuation's copy in the heap
    /// (#945), on top of this stack: its re-entry. One word is written in
    /// what this stack now holds, the outermost frame's distance to the
    /// frame it sits above; the copy is not written. Does nothing for an
    /// empty capture. Refused, with the stack as it was, where the buffer
    /// has no room for the capture's words.
    pub(crate) fn append_words(&mut self, captured: StackCopy<'_>) -> Result<(), NoRoom> {
        if captured.base == 0 {
            return Ok(());
        }
        let at = self.words.len();
        extend_words(&mut self.words, captured.words)?;
        // The frame the capture lands above keeps its pc in its header
        // from here: written after the copy, which a refusal leaves
        // undone, and before `base` moves.
        self.spill_pc();
        let outermost = at + HEADER_WORDS;
        let link = self.header(outermost, LINK);
        link.set(link_word(outermost - self.base, link_num_regs(link.get())));
        self.base = at + captured.base;
        self.load_top();
        Ok(())
    }

    /// Set the register of its caller that the outermost of the frames
    /// [`Self::append`] put at byte offset `bytes` returns into.
    pub(crate) fn set_return_reg_at(&mut self, bytes: usize, return_reg: Reg) {
        self.set_return_reg_of(bytes / WORD_BYTES + HEADER_WORDS, return_reg);
    }

    /// Drop every frame.
    pub(crate) fn clear(&mut self) {
        self.words.truncate(0);
        self.base = 0;
        self.pc = 0;
        self.top_code.set(NO_CODE);
    }

    /// Assert that the frames tile the buffer: each window ends where the
    /// header above it starts, the top one ends the buffer, the walk down
    /// from the top meets the base, and the stack's copy of the top frame's
    /// code word is that word (#714, `PRD/GC_PRD.md` §11.1, invariant 1).
    /// O(depth).
    pub(crate) fn assert_frames_tile(&self) {
        let mut end = self.words.len();
        for frame in self.frames() {
            assert_eq!(
                frame.register_base + frame.num_regs as usize,
                end,
                "the window of the frame whose registers start at word {} does not end \
                 where the frame above it starts: a word lies outside every frame (#714)",
                frame.register_base
            );
            end = frame.register_base - HEADER_WORDS;
        }
        assert_eq!(end, 0, "the frames do not reach the stack's base");
        assert_eq!(
            self.top_code.get(),
            self.top().map_or(NO_CODE, |frame| frame.desc),
            "the stack's copy of the top frame's code word is not the word"
        );
    }
}

#[cfg(test)]
impl<B: Buffer> FrameStack<B> {
    /// The words a continuation's object would hold of `captured`, and its
    /// base: what [`Self::copy_from_words`] and [`Self::append_words`] read.
    fn payload_of(captured: &FrameStack) -> (Vec<ValueSlot>, usize) {
        let (words, base) = captured.words_to_copy(0);
        let copy = words.to_vec();
        make_bottom_frame(&copy);
        (copy, base)
    }

    /// [`Self::copy_from_words`] of a captured copy, for the tests.
    pub(crate) fn copy_from(&mut self, captured: &FrameStack) -> Result<(), NoRoom> {
        let (words, base) = Self::payload_of(captured);
        self.copy_from_words(StackCopy {
            words: VectorElements::of_run(&words),
            base,
        })
    }

    /// [`Self::append_words`] of a captured copy, for the tests.
    pub(crate) fn append(&mut self, captured: &FrameStack) -> Result<(), NoRoom> {
        let (words, base) = Self::payload_of(captured);
        self.append_words(StackCopy {
            words: VectorElements::of_run(&words),
            base,
        })
    }
}

#[cfg(test)]
impl FrameStack {
    /// A stack of one frame of `code`, running `closure` at pc 0, whose
    /// window holds `registers`: for the tests that build a snapshot by
    /// hand.
    pub(crate) fn holding(
        code: CodeRef,
        closure: TaggedValue,
        registers: &[TaggedValue],
    ) -> FrameStack {
        let mut stack = <FrameStack>::default();
        let base = stack
            .push(code, closure, 0, registers.len() as u16, TaggedValue::NULL)
            .expect("a vector grows");
        for (slot, &value) in stack.words[base..].iter().zip(registers) {
            slot.set(value);
        }
        stack
    }
}

/// The frames of a [`FrameStack`], top first, or of a continuation's copy
/// of one ([`Frames::of_copy`]).
pub(crate) struct Frames<'a> {
    /// The stack's words.
    words: &'a [ValueSlot],
    /// The top frame's first register, and its pc, which the stack keeps
    /// beside its words.
    top: usize,
    pc: usize,
    /// The first register of the frame to answer next, or 0 after the
    /// bottom one.
    base: usize,
}

impl<'a> Frames<'a> {
    /// The frames of a continuation's copy of a stack (#945), as the
    /// capture writes them, before a word names the object: its words, which a
    /// capture's pass writes through (`gc_roots::retire_snapshot`), and its
    /// base. The top frame's pc is in its header, where
    /// [`FrameStack::words_to_copy`] put it.
    pub(crate) fn of_copy(words: &'a [ValueSlot], base: usize) -> Self {
        let pc = match base {
            0 => 0,
            base => meta_pc(words[base - META].get()),
        };
        Frames {
            words,
            top: base,
            pc,
            base,
        }
    }
}

impl<'a> Iterator for Frames<'a> {
    type Item = CallFrame<'a>;

    #[inline(always)]
    fn next(&mut self) -> Option<CallFrame<'a>> {
        let base = self.base;
        if base == 0 {
            return None;
        }
        let top = base == self.top;
        // One range check for the header's five words.
        let header = &self.words[base - HEADER_WORDS..base];
        let link = header[HEADER_WORDS - LINK].get();
        let meta = header[HEADER_WORDS - META].get();
        // The bottom frame's distance is its own base, so this ends at 0.
        self.base = base - link_distance(link);
        Some(CallFrame {
            // The top frame's pc is the stack's own (the module's comment).
            pc: if top { self.pc } else { meta_pc(meta) },
            register_base: base,
            num_regs: link_num_regs(link),
            closure: header[HEADER_WORDS - CLOSURE].get(),
            return_reg: meta_return_reg(meta),
            desc: header[HEADER_WORDS - CODE].get(),
            _stack: std::marker::PhantomData,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::code_object::{Arity, CodeBody, CodeObject, CodeObjectId};

    fn code(id: u64, num_regs: u16) -> Rc<CodeObject> {
        Rc::new(CodeObject {
            body: CodeBody {
                id: CodeObjectId(id),
                name: None,
                instructions: vec![],
                num_regs,
                arity: Arity::Fixed(0),
                num_free: 0,
                source_map: vec![],
                register_roots: None,
                escaped: Default::default(),
                tier: Default::default(),
            },
            constants: vec![],
            links: patina_core::LinkTable::empty(),
        })
    }

    /// `code` as a frame names it: a fixnum of its id stands in for its
    /// descriptor's word, which the stack compares and stores and never
    /// reads through (#942).
    fn r(code: &Rc<CodeObject>) -> CodeRef {
        CodeRef::hand_built(TaggedValue::fixnum(code.id.0 as i64), code)
    }

    const FILL: TaggedValue = TaggedValue::NULL;

    /// A stack of three frames of 2, 0 and 3 registers, the middle one at
    /// pc 7 and the bottom one at pc 4.
    fn three() -> FrameStack {
        let mut stack = <FrameStack>::default();
        stack
            .push(r(&code(1, 2)), TaggedValue::FALSE, 0, 2, FILL)
            .unwrap();
        stack.set_pc(4);
        stack
            .push(r(&code(2, 0)), TaggedValue::TRUE, 1, 0, FILL)
            .unwrap();
        stack.set_pc(7);
        stack
            .push(r(&code(3, 3)), TaggedValue::FALSE, 9, 3, FILL)
            .unwrap();
        stack
    }

    /// The id a test's code word stands for (`r`).
    fn id_of(desc: TaggedValue) -> u64 {
        desc.as_fixnum().expect("a test's code word") as u64
    }

    fn shape<B: Buffer>(stack: &FrameStack<B>) -> Vec<(u64, usize, usize, u16, Reg)> {
        stack
            .frames()
            .map(|f| {
                (
                    id_of(f.desc),
                    f.pc,
                    f.register_base,
                    f.num_regs,
                    f.return_reg,
                )
            })
            .collect()
    }

    #[test]
    fn a_header_word_keeps_its_fields() {
        let link = link_word(65_540, u16::MAX);
        assert_eq!(
            (link_distance(link), link_num_regs(link)),
            (65_540, u16::MAX)
        );
        assert!(link.is_fixnum());
        let meta = meta_word(MAX_INSTRUCTIONS - 1, u16::MAX);
        assert_eq!(
            (meta_pc(meta), meta_return_reg(meta)),
            (MAX_INSTRUCTIONS - 1, u16::MAX)
        );
        assert!(meta.is_fixnum());
        // The pc is the low half of the word, shifted past the tag (A3).
        assert_eq!(meta_word(5, 0).raw(), 5 << 3);
        assert_eq!(meta_word(0, 1).raw(), 1 << 35);
        assert_eq!(link_word(1, 1).raw(), (8 << 3) | (1 << 35));
        // The code word is the descriptor's word as it is given (#942).
        let mut stack = <FrameStack>::default();
        let c = code(1, 0);
        let base = stack.push(r(&c), TaggedValue::FALSE, 0, 0, FILL).unwrap();
        assert_eq!(stack.words()[base - CODE].get(), r(&c).desc);
    }

    #[test]
    fn frames_are_walked_from_the_top_with_the_top_frames_pc() {
        let mut stack = three();
        stack.set_pc(2);
        assert_eq!(
            shape(&stack),
            [(3, 2, 17, 3, 9), (2, 7, 12, 0, 1), (1, 4, 5, 2, 0)]
        );
        assert_eq!(stack.frame_count(), 3);
        assert_eq!(stack.register_count(), 5);
        assert_eq!(stack.bytes(), 20 * 8);
        assert_eq!(stack.top_frame_bytes(), 12 * 8);
        assert_eq!(stack.caller_base(), Some(12));
        stack.assert_frames_tile();
    }

    /// The census's hooks are handed the stack's shape, which is a walk of
    /// the frames, and a build without the census must not make it: a
    /// collection or a capture of a deep stack would pay for a number
    /// nothing reads.
    #[test]
    fn the_census_shape_is_walked_only_in_a_census_build() {
        let stack = three();
        let walked = (stack.frame_count(), stack.register_count());
        assert_eq!(walked, (3, 5));
        let expected = if patina_core::census::GC_CENSUS {
            walked
        } else {
            (0, 0)
        };
        assert_eq!(stack.census_shape(), expected);
    }

    #[test]
    fn a_pop_answers_the_return_register_and_takes_up_the_callers_pc() {
        let mut stack = three();
        assert_eq!(stack.pop(), 9);
        assert_eq!((stack.base(), stack.pc(), stack.bytes()), (12, 7, 12 * 8));
        assert_eq!(stack.pop(), 1);
        assert_eq!((stack.base(), stack.pc(), stack.bytes()), (5, 4, 7 * 8));
        assert_eq!(stack.caller_base(), None);
        assert_eq!(stack.pop(), 0);
        assert_eq!((stack.base(), stack.pc(), stack.bytes()), (0, 0, 0));
        assert!(stack.is_empty() && stack.top().is_none());
        stack.assert_frames_tile();
    }

    /// A return inside a recursion: the caller runs the callee's code, so
    /// the pop takes up its pc and nothing else. Without it the caller
    /// resumes where the callee stopped, and a recursion never ends.
    #[test]
    fn a_pop_inside_a_run_takes_up_the_callers_pc() {
        let f = code(1, 1);
        let mut stack = <FrameStack>::default();
        stack.push(r(&f), TaggedValue::FALSE, 0, 1, FILL).unwrap();
        stack.set_pc(6);
        stack.push(r(&f), TaggedValue::FALSE, 3, 1, FILL).unwrap();
        stack.set_pc(4);
        assert_eq!((stack.pop(), stack.pc()), (3, 6));
        assert_eq!(stack.top_code_word(), r(&f).desc);
        stack.assert_frames_tile();
    }

    /// What the dispatch loop starts from, the pc and the top frame's code
    /// word, the stack's copies of them, follow a push, a pop and a cut
    /// (#942).
    #[test]
    fn the_stacks_copies_follow_the_top_frame() {
        let mut stack = three();
        assert_eq!(stack.top_code_word(), TaggedValue::fixnum(3));
        assert_eq!(stack.pc(), 0);
        stack.pop();
        assert_eq!(stack.pc(), 7);
        assert_eq!(stack.top_code_word(), TaggedValue::fixnum(2));
        stack.truncate(0);
        assert_eq!(stack.top_code_word(), NO_CODE, "no frame, no descriptor");
        // A word a moving collector wrote into the top frame's header, which
        // the copy takes back after the walk.
        let stack = three();
        let base = stack.base();
        stack.words()[base - CODE].set(TaggedValue::fixnum(30));
        stack.reload_top_code();
        assert_eq!(stack.top_code_word(), TaggedValue::fixnum(30));
    }

    #[test]
    fn a_cut_drops_the_frames_above_it() {
        let mut stack = three();
        stack.truncate(12 * 8);
        assert_eq!(shape(&stack), [(2, 7, 12, 0, 1), (1, 4, 5, 2, 0)]);
        stack.assert_frames_tile();
        // A cut at or past the top drops nothing.
        stack.truncate(12 * 8);
        stack.truncate(usize::MAX);
        assert_eq!(stack.frame_count(), 2);
        stack.truncate(0);
        assert!(stack.is_empty());
        assert_eq!((stack.base(), stack.pc()), (0, 0));
    }

    #[test]
    fn the_copies_below_and_above_a_depth_are_stacks_of_their_own() {
        let mut stack = three();
        stack.set_pc(2);
        let below = stack.below(7 * 8);
        assert_eq!(shape(&below), [(1, 4, 5, 2, 0)]);
        below.assert_frames_tile();
        let none = stack.below(0);
        assert!(none.is_empty() && none.words().is_empty());

        let above = stack.above(7 * 8);
        // The same frames, their registers counted from the copy's base.
        assert_eq!(shape(&above), [(3, 2, 10, 3, 9), (2, 7, 5, 0, 1)]);
        assert_eq!(above.bytes(), 13 * 8);
        let empty = stack.above(stack.bytes());
        assert!(empty.is_empty() && empty.base() == 0);
    }

    #[test]
    fn appended_frames_are_walked_through_to_the_frame_they_sit_above() {
        let stack = three();
        let captured = stack.above(7 * 8);
        // Onto a stack whose top frame is another size.
        let mut live = <FrameStack>::default();
        live.push(r(&code(7, 6)), TaggedValue::FALSE, 0, 6, FILL)
            .unwrap();
        live.set_pc(3);
        let at = live.bytes();
        live.append(&captured).unwrap();
        live.set_return_reg_at(at, 5);
        assert_eq!(
            shape(&live),
            [(3, 0, 21, 3, 9), (2, 7, 16, 0, 5), (7, 3, 5, 6, 0)]
        );
        live.assert_frames_tile();
        // And onto an empty one, where the outermost frame is the bottom.
        let mut bare = <FrameStack>::default();
        bare.append(&captured).unwrap();
        assert_eq!(shape(&bare), [(3, 0, 10, 3, 9), (2, 7, 5, 0, 1)]);
        bare.assert_frames_tile();
        assert_eq!(bare.pop(), 9);
        assert_eq!(bare.pop(), 1);
        assert!(bare.is_empty());
    }

    fn ids<B: Buffer>(stack: &FrameStack<B>) -> Vec<u64> {
        stack.frames().map(|f| id_of(f.desc)).collect()
    }

    /// A live stack in the smallest reservation there is, one page.
    fn one_page() -> LiveStack {
        LiveStack::reserved(1, 1)
    }

    /// The live stack's words are in a reservation (#908's 7c): they are
    /// where it starts however many there are, and a frame that would end
    /// past it is refused with nothing written. A frame that ends at it
    /// is not.
    #[test]
    fn a_live_stack_never_moves_and_refuses_a_frame_past_its_end() {
        // 65 words a frame, which divides no page: some words are left.
        let f = code(1, 60);
        let frame = HEADER_WORDS + 60;
        let mut stack = one_page();
        let room = stack.capacity_bytes() / WORD_BYTES;
        let first = stack.base_address();
        assert_eq!(stack.top_address(), first);
        for i in 0..room / frame {
            let base = stack.push(r(&f), TaggedValue::FALSE, 0, 60, FILL);
            assert_eq!(base, Ok(i * frame + HEADER_WORDS));
        }
        let held = room / frame * frame;
        assert_eq!(stack.words().as_ptr() as usize, first);
        assert_eq!(stack.base_address(), first);
        assert_eq!(stack.top_address(), first + held * WORD_BYTES);

        // The page has room for less than another frame.
        stack.set_pc(7);
        let before = (shape(&stack), stack.bytes());
        assert_eq!(
            stack.push(r(&f), TaggedValue::FALSE, 0, 60, FILL),
            Err(NoRoom)
        );
        let g = code(2, 60);
        assert_eq!(
            stack.push(r(&g), TaggedValue::FALSE, 0, 60, FILL),
            Err(NoRoom)
        );
        assert_eq!((shape(&stack), stack.bytes()), before);
        stack.assert_frames_tile();

        // A frame of exactly the words left ends at the reservation's end,
        // and after it not even a header fits.
        let left = room - held;
        assert!(
            left >= HEADER_WORDS,
            "the test's frame leaves room for a header"
        );
        let last = code(3, (left - HEADER_WORDS) as u16);
        let base = stack.push(r(&last), TaggedValue::FALSE, 0, last.num_regs, FILL);
        assert_eq!(base, Ok(held + HEADER_WORDS));
        assert_eq!(stack.bytes(), stack.capacity_bytes());
        assert_eq!(
            stack.push(r(&code(4, 0)), TaggedValue::FALSE, 0, 0, FILL),
            Err(NoRoom)
        );
        stack.assert_frames_tile();
        // A pop gives the room back.
        stack.pop();
        assert_eq!(stack.pc(), 7);
        assert!(
            stack
                .push(r(&code(4, 0)), TaggedValue::FALSE, 0, 0, FILL)
                .is_ok()
        );
    }

    /// A tail call whose window must grow past the reservation is refused
    /// with the frame as it was: its code, its closure, its window, and no
    /// reference taken for the code it was to run.
    #[test]
    fn a_tail_call_that_cannot_grow_its_window_is_refused_with_the_frame_as_it_was() {
        let mut stack = one_page();
        let room = stack.capacity_bytes() / WORD_BYTES;
        let small = code(1, 1);
        stack
            .push(r(&small), TaggedValue::TRUE, 3, 1, FILL)
            .unwrap();
        stack.set_pc(5);
        let before = (shape(&stack), stack.bytes(), stack.top_closure());

        let wide = code(2, (room - HEADER_WORDS + 1) as u16);
        assert_eq!(
            stack.replace_top(r(&wide), TaggedValue::FALSE, FILL),
            Err(NoRoom)
        );
        assert_eq!((shape(&stack), stack.bytes(), stack.top_closure()), before);
        assert_eq!(stack.top_code_word(), r(&small).desc);
        stack.assert_frames_tile();

        // One whose window ends at the reservation's end grows into it.
        let fits = code(3, (room - HEADER_WORDS) as u16);
        stack
            .replace_top(r(&fits), TaggedValue::FALSE, FILL)
            .unwrap();
        assert_eq!(stack.bytes(), stack.capacity_bytes());
        assert_eq!(ids(&stack), [3]);
        stack.assert_frames_tile();
    }

    /// A delimited re-entry and a full arrival that the reservation cannot
    /// hold are refused with the stack as it was, and one it can hold
    /// lands at the reservation's base.
    #[test]
    fn an_append_or_an_arrival_past_the_reservation_is_refused_with_the_stack_as_it_was() {
        let (f, g) = (code(1, 1), code(2, 59));
        let mut stack = one_page();
        let room = stack.capacity_bytes() / WORD_BYTES;
        let first = stack.base_address();
        stack.push(r(&f), TaggedValue::FALSE, 0, 1, FILL).unwrap();
        stack.set_pc(3);
        let frames_of_g = |frames: usize| {
            let mut copy = <FrameStack>::default();
            for _ in 0..frames {
                copy.push(r(&g), TaggedValue::FALSE, 0, 59, FILL).unwrap();
            }
            copy
        };
        // More frames than the page holds, and as many as it holds with
        // the frame that is there.
        let big = frames_of_g(room / (HEADER_WORDS + 59) + 1);
        let full = frames_of_g(room / (HEADER_WORDS + 59));
        let before = (shape(&stack), stack.bytes());

        assert_eq!(stack.append(&big), Err(NoRoom));
        assert_eq!(stack.append(&full), Err(NoRoom));
        assert_eq!(stack.copy_from(&big), Err(NoRoom));
        assert_eq!((shape(&stack), stack.bytes()), before);
        assert_eq!(stack.pc(), 3);
        stack.assert_frames_tile();

        // What fits arrives where the stack starts, in place of the frame
        // that was there, and can be appended to.
        stack.copy_from(&full).unwrap();
        assert_eq!(shape(&stack), shape(&full));
        assert_eq!(
            (stack.base_address(), stack.words().as_ptr() as usize),
            (first, first)
        );
        stack.assert_frames_tile();
        stack.copy_from(&frames_of_g(1)).unwrap();
        stack.append(&frames_of_g(2)).unwrap();
        assert_eq!(ids(&stack), [2, 2, 2]);
        stack.assert_frames_tile();
    }

    #[test]
    fn a_tail_call_leaves_the_window_its_codes_size() {
        let mut stack = three();
        stack.set_pc(5);
        // Code of fewer registers: the window gives the others back.
        stack
            .replace_top(r(&code(4, 2)), TaggedValue::TRUE, FILL)
            .unwrap();
        assert_eq!(stack.bytes(), 19 * 8);
        assert_eq!(shape(&stack)[0], (4, 0, 17, 2, 9));
        stack.assert_frames_tile();
        // Code of more: it grows, and the new registers hold the fill.
        stack
            .replace_top(r(&code(5, 6)), TaggedValue::TRUE, TaggedValue::fixnum(7))
            .unwrap();
        assert_eq!(shape(&stack)[0], (5, 0, 17, 6, 9));
        assert_eq!(
            stack.words()[19..]
                .iter()
                .map(ValueSlot::get)
                .collect::<Vec<_>>(),
            [TaggedValue::fixnum(7); 4]
        );
        assert_eq!(stack.top_closure(), Some(TaggedValue::TRUE));
        stack.assert_frames_tile();
        stack.set_pc(3);
        stack.restart_top(TaggedValue::FALSE);
        assert_eq!(
            (stack.pc(), stack.top_closure()),
            (0, Some(TaggedValue::FALSE))
        );
        // A stub's next round, in other code and then in its own.
        let next = code(6, 6);
        stack.recode_top(r(&next));
        stack.set_top_return_reg(2);
        assert_eq!(shape(&stack)[0], (6, 0, 17, 6, 2));
        stack.set_pc(4);
        stack.recode_top(r(&next));
        assert_eq!(shape(&stack)[0], (6, 0, 17, 6, 2));
        stack.assert_frames_tile();
    }

    // ── The top frame by addresses (#1422) ──────────────────────────────

    /// Two stacks go through the same pushes, returns and tail calls, one by
    /// its own methods and one by [`Top`]'s, given back to it at every step,
    /// or at every fifth: they hold the same words, and say the same of
    /// their top frame.
    #[test]
    fn frames_moved_by_address_are_the_stacks_own() {
        for every in [1, 5] {
            let mut own = LiveStack::reserved(1 << 20, 1 << 20);
            let mut lent = LiveStack::reserved(1 << 20, 1 << 20);
            let bottom = code(1, 3);
            for stack in [&mut own, &mut lent] {
                stack
                    .push(r(&bottom), TaggedValue::FALSE, 0, 3, FILL)
                    .unwrap();
            }
            let (mut top, mut pc) = lent.lend_top();
            assert_eq!(pc, 0);
            let mut running = r(&bottom).desc;
            let mut depth = 1;
            let mut seed = 0x9e37_79b9_u64;
            for step in 0..2_000_u64 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let regs = (seed >> 8) as u16 % 20;
                let next = code(2 + (seed >> 16) % 50, regs);
                let closure = TaggedValue::fixnum(step as i64);
                let before = (seed >> 24) as usize % 1000;
                own.set_pc(before);
                // SAFETY: `top` is `lent`'s, and the one the step before made
                // of it; and each new register is written below.
                unsafe {
                    match seed % 4 {
                        0 | 1 if depth < 40 => {
                            let dst = (seed >> 40) as Reg;
                            own.push(r(&next), closure, dst, regs, FILL).unwrap();
                            top = top
                                .push(before, r(&next).desc, closure, dst, regs)
                                .expect("room for it");
                            for reg in 0..regs {
                                top.reg(reg).set(FILL);
                            }
                            (running, pc, depth) = (r(&next).desc, 0, depth + 1);
                        }
                        2 if depth > 1 => {
                            let dst = own.pop();
                            let (caller, register) = top.caller();
                            assert_eq!(register, dst);
                            top = caller;
                            (running, pc) = top.code_and_pc();
                            depth -= 1;
                        }
                        _ if r(&next).desc == running => {
                            own.restart_top(closure);
                            top.restart(closure);
                            pc = 0;
                        }
                        _ => {
                            own.replace_top(r(&next), closure, FILL).unwrap();
                            assert!(top.replace(r(&next).desc, closure, regs, FILL));
                            (running, pc) = (r(&next).desc, 0);
                        }
                    }
                    assert_eq!(pc, own.pc());
                    assert_eq!(running, own.top_code_word());
                    assert_eq!(
                        top.header_address(),
                        lent.address_of((own.base() - HEADER_WORDS) * WORD_BYTES)
                    );
                    assert_eq!(top.num_regs(), own.top_end() - own.base());
                    assert_eq!(top.closure(), own.top_closure().unwrap());
                    if step % every == 0 {
                        lent.take_top(top, pc, running);
                        (top, pc) = lent.lend_top();
                        assert_eq!(pc, own.pc());
                        let words = |stack: &LiveStack| {
                            let words = stack.words().iter().map(ValueSlot::get);
                            words.collect::<Vec<_>>()
                        };
                        // The top frame's pc is in no word but its stack's.
                        assert_eq!(words(&lent), words(&own), "step {step}");
                        lent.assert_frames_tile();
                    }
                }
            }
        }
    }

    /// A push or a tail call for which the stack has no room granted leaves
    /// the frame as it was, for the stack's own methods, which grant it.
    #[test]
    fn a_frame_with_no_room_granted_is_not_written() {
        let mut stack = LiveStack::reserved(1 << 20, 1 << 20);
        let f = code(1, 3);
        stack.push(r(&f), TaggedValue::TRUE, 7, 3, FILL).unwrap();
        stack.set_pc(5);
        let words = |stack: &LiveStack| {
            let words = stack.words().iter().map(ValueSlot::get);
            words.collect::<Vec<_>>()
        };
        let before = words(&stack);
        let (mut top, pc) = stack.lend_top();
        top.granted = top.end.wrapping_add(HEADER_WORDS + 2);
        let next = r(&code(2, 3)).desc;
        // SAFETY: the stack's own top frame.
        unsafe {
            assert!(top.push(pc, next, TaggedValue::FALSE, 0, 3).is_none());
            assert!(!top.replace(next, TaggedValue::FALSE, 3 + 8, FILL));
            stack.take_top(top, pc, r(&f).desc);
            assert_eq!(words(&stack), before);
            // And exactly the room there is does.
            assert!(top.push(pc, next, TaggedValue::FALSE, 0, 2).is_some());
            assert!(top.replace(next, TaggedValue::FALSE, 3 + 7, FILL));
        }
    }

    // ── The reservation's pages (4d.8, #909) ────────────────────────────

    /// A frame of the pages' tests: 1,000 registers, 8,040 bytes.
    const WIDE: u16 = 1000;

    /// Push frames of [`WIDE`] registers, each holding `#t`, until the
    /// stack holds at least `bytes`.
    fn fill_to(stack: &mut LiveStack, f: &Rc<CodeObject>, bytes: usize) {
        while stack.bytes() < bytes {
            stack
                .push(r(f), TaggedValue::FALSE, 0, WIDE, TaggedValue::TRUE)
                .unwrap();
        }
    }

    /// Pop frames until the stack holds at most `bytes`.
    fn drain_to(stack: &mut LiveStack, bytes: usize) {
        while stack.bytes() > bytes {
            stack.pop();
        }
    }

    /// The raw word of a register near `bytes` into the reservation, in
    /// whichever frame of [`WIDE`] registers [`fill_to`] put there, read
    /// where it lies whether or not the stack still holds it: `#t`'s word
    /// once a frame was pushed over it, and zero on a page that was never
    /// written or has been given back.
    fn word_near(stack: &LiveStack, bytes: usize) -> u64 {
        let frame = HEADER_WORDS + WIDE as usize;
        let index = bytes / WORD_BYTES / frame * frame + HEADER_WORDS + 7;
        assert!(index < stack.capacity_bytes() / WORD_BYTES);
        // SAFETY: the index is inside the reservation, which is readable
        // from end to end and zero where it is unwritten; a word is plain
        // data.
        unsafe { (*stack.words.first().add(index)).get().raw() }
    }

    /// Where the first word past the stack's top and under `bytes` that is not
    /// zero is, if there is one.
    fn first_word_past_the_top(stack: &LiveStack, bytes: usize) -> Option<usize> {
        assert!(stack.bytes() < bytes && bytes <= stack.capacity_bytes());
        // SAFETY: as in `word_near`.
        (stack.bytes() / WORD_BYTES..bytes / WORD_BYTES)
            .find(|&at| unsafe { (*stack.words.first().add(at)).get().raw() } != 0)
    }

    const MIB: usize = 1 << 20;
    const STEP: usize = GRANT_WORDS * WORD_BYTES;

    /// The stack is granted room in steps, and what it was granted is what
    /// it holds committed: the figure `(gc-stats)` reads, published on the
    /// carrier where it moves. The poll word goes with it, so that compiled
    /// code calls nothing whose frame would end above that.
    #[test]
    fn the_stack_is_granted_room_in_steps_and_publishes_what_it_holds() {
        let carrier = Carrier::new();
        let mut stack = LiveStack::reserved_on(8 * MIB, MIB, Pin::clone(&carrier));
        assert_eq!((stack.committed_bytes(), carrier.stack_committed()), (0, 0));
        let base = stack.words.first().addr();
        let polled = || carrier.limit() - base;
        assert_eq!(polled(), 1);
        let f = code(1, WIDE);
        fill_to(&mut stack, &f, 1);
        assert_eq!(stack.committed_bytes(), STEP, "the first frame: one step");
        fill_to(&mut stack, &f, STEP - 8040);
        assert_eq!(stack.committed_bytes(), STEP, "within it: no more");
        fill_to(&mut stack, &f, STEP + 1);
        assert_eq!(stack.committed_bytes(), 2 * STEP, "past it: the next");
        assert_eq!(carrier.stack_committed(), 2 * STEP);
        assert_eq!(polled(), 2 * STEP + 1);
        carrier.set_stack_limit(base + STEP);
        assert_eq!(polled(), STEP, "the stack's own limit is below");
        carrier.set_stack_limit(base + 7 * MIB);
        assert_eq!(polled(), 2 * STEP + 1);
        // An append and an arrival are granted room as a push is.
        let captured = stack.copy();
        stack.append(&captured).unwrap();
        let held = stack.bytes().next_multiple_of(STEP);
        assert_eq!(
            (stack.committed_bytes(), carrier.stack_committed()),
            (held, held)
        );
        assert_eq!(polled(), held + 1);
        stack.assert_frames_tile();
        // The last step ends at the reservation's end, and nothing is
        // granted past it.
        let nearly = stack.capacity_bytes() - 8040;
        fill_to(&mut stack, &f, nearly);
        assert_eq!(stack.committed_bytes(), stack.capacity_bytes());
        assert_eq!(
            stack.push(r(&f), TaggedValue::FALSE, 0, WIDE, TaggedValue::TRUE),
            Err(NoRoom)
        );
        assert_eq!(carrier.stack_committed(), stack.capacity_bytes());
    }

    /// An observation gives back the pages above what the stack reached
    /// since the observation before, so a recursion's pages go at the
    /// second observation after it returns, and what is under the mark
    /// stays, the frames still on the stack among it.
    #[test]
    fn an_observation_gives_back_what_the_stack_did_not_reach_since_the_one_before() {
        assert_ne!(TaggedValue::TRUE.raw(), 0);
        let carrier = Carrier::new();
        let mut stack = LiveStack::reserved_on(8 * MIB, MIB, Pin::clone(&carrier));
        let f = code(1, WIDE);
        fill_to(&mut stack, &f, 4 * MIB);
        let deep = stack.bytes().next_multiple_of(STEP);
        assert_eq!(stack.committed_bytes(), deep);
        // Back to a little over 1.5 MiB, which the stack keeps holding.
        drain_to(&mut stack, 3 * MIB / 2 + 100_000);
        let kept = stack.bytes().next_multiple_of(STEP);
        let frames = shape(&stack);
        assert_ne!(word_near(&stack, 3 * MIB), 0, "written by the descent");

        // The first observation after the return: the period it ends went
        // to 4 MiB, so nothing goes. What is past the top is cleared.
        stack.observe();
        assert_eq!(stack.committed_bytes(), deep);
        assert_eq!(first_word_past_the_top(&stack, deep), None);

        // The second: the stack has not been above its top since.
        stack.observe();
        assert_eq!(
            (stack.committed_bytes(), carrier.stack_committed()),
            (kept, kept)
        );
        assert_eq!(carrier.limit() - stack.words.first().addr(), kept + 1);
        assert_eq!(first_word_past_the_top(&stack, deep), None);
        assert_ne!(word_near(&stack, MIB), 0, "and not from under the top");
        assert_eq!(shape(&stack), frames);
        stack.assert_frames_tile();
        for frame in stack.frames() {
            let base = frame.register_base;
            assert!(
                stack.words()[base..base + WIDE as usize]
                    .iter()
                    .all(|word| word.get() == TaggedValue::TRUE)
            );
        }

        // A third changes nothing, and the stack grows over the pages
        // that went as over any it never wrote.
        stack.observe();
        assert_eq!(stack.committed_bytes(), kept);
        fill_to(&mut stack, &f, 4 * MIB);
        assert_eq!(stack.committed_bytes(), deep);
        assert_ne!(word_near(&stack, 3 * MIB), 0);
        stack.assert_frames_tile();
    }

    /// The hysteresis: a stack that goes as deep between every two
    /// observations keeps its pages, with nothing given back and written
    /// again; and one that goes less deep each time gives back only what
    /// lies above the deepest it went in the period.
    #[test]
    fn a_stack_that_goes_as_deep_in_every_period_keeps_its_pages() {
        let mut stack = LiveStack::reserved(8 * MIB, MIB);
        let f = code(1, WIDE);
        fill_to(&mut stack, &f, 4 * MIB);
        let deep = stack.committed_bytes();
        for _ in 0..10 {
            drain_to(&mut stack, 0);
            stack.observe();
            assert_eq!(stack.committed_bytes(), deep, "no page went back");
            assert_eq!(first_word_past_the_top(&stack, deep), None);
            fill_to(&mut stack, &f, 4 * MIB);
        }
        // A period that reaches only 3 MiB gives back what is above that.
        drain_to(&mut stack, 0);
        stack.observe();
        fill_to(&mut stack, &f, 3 * MIB);
        let reached = stack.bytes().next_multiple_of(STEP);
        drain_to(&mut stack, 0);
        stack.observe();
        assert_eq!(stack.committed_bytes(), reached);
        assert_eq!(first_word_past_the_top(&stack, deep), None);
    }

    /// The first MiB is never given back: a stack that moves within it
    /// makes no call to the system at any observation.
    #[test]
    fn the_first_mebibyte_is_never_given_back() {
        let mut stack = LiveStack::reserved(8 * MIB, MIB);
        let f = code(1, WIDE);
        fill_to(&mut stack, &f, 3 * STEP);
        let held = stack.committed_bytes();
        assert!(held <= MIB);
        drain_to(&mut stack, 0);
        for _ in 0..3 {
            stack.observe();
            assert_eq!(stack.committed_bytes(), held);
        }
        // Past it, what goes back is what lies above the first MiB.
        fill_to(&mut stack, &f, 2 * MIB);
        drain_to(&mut stack, 0);
        stack.observe();
        stack.observe();
        assert_eq!(stack.committed_bytes(), MIB);
        assert_eq!(first_word_past_the_top(&stack, 3 * MIB), None);
    }
}
