//! The way from Rust into compiled code: one small generated function, which
//! has the platform's calling convention outside and a fragment's inside.

use super::code_memory::CodeMemory;
use super::translate::Compiler;
use patina_core::tagged_value::TaggedValue;
use patina_core::{Mutator, ValueSlot};
use std::sync::OnceLock;

/// What a fragment answers.
#[repr(C)]
#[derive(Debug)]
pub(super) struct Left {
    /// Why it came back, over the pc to go on at.
    pub(super) exit: u64,
    /// The header of the frame that is on top now.
    pub(super) frame: *const ValueSlot,
}

type Enter = unsafe extern "C" fn(
    code: usize,
    vm: *const Mutator,
    frame: *const ValueSlot,
    word: TaggedValue,
) -> Left;

/// The entry function, which the whole process shares.
#[derive(Clone, Copy)]
pub(super) struct Entry(Enter);

impl Entry {
    /// `None` where the tier does not run: a processor or a system it is not
    /// for, or one that refuses executable memory.
    pub(super) fn get() -> Option<Entry> {
        static ENTRY: OnceLock<Option<Entry>> = OnceLock::new();
        *ENTRY.get_or_init(|| {
            let function = Compiler::new()?.entry().ok()?;
            let mut memory = CodeMemory::new(function.bytes.len())?;
            let at = memory.add(vec![function])?[0];
            // It is there for the process's life.
            std::mem::forget(memory);
            // SAFETY: the function just made, which `Compiler::entry` gives
            // this type's signature, in the platform's convention.
            Some(Entry(unsafe { std::mem::transmute::<usize, Enter>(at) }))
        })
    }

    /// Run the fragment at `code`.
    ///
    /// # Safety
    /// `code` is the address of a fragment whose memory is still there, and
    /// `vm`, `frame` and `word` are what that fragment takes. It may write the
    /// frame's words, and those past them that `vm` says are the stack's, and
    /// no reference to any of them is live.
    #[inline(always)]
    pub(super) unsafe fn enter(
        self,
        code: usize,
        vm: *const Mutator,
        frame: *const ValueSlot,
        word: TaggedValue,
    ) -> Left {
        // SAFETY: the caller's.
        unsafe { (self.0)(code, vm, frame, word) }
    }
}
