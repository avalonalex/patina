//! How deep the VM's register stack is (#903, #908).

/// A depth of the register stack: where a prompt was established, where a
/// delimited capture starts, and where a dispatch loop stops.
/// `ExecutionState::depth` reads the live stack's, and each continuation
/// snapshot answers its own.
///
/// It is the stack's top as a byte offset from its base
/// (`PRD/GC_PRD.md` §11.1), since GC stage 4d.7b (#908); until then it
/// counted frames. The machine compares depths, takes the smaller of two and
/// moves one from one stack to another ([`Depth::relocate`]), and none of
/// that reads the offset. What does is the stack's own cuts and copies
/// ([`Depth::bytes`]).
///
/// **A depth names a place between two frames,** and so does one moved with the
/// frames it was recorded among, a carried prompt's. A handler had a depth too
/// until #922, by which a return knew that its thunk was over; a frame of its
/// own says that now (`control::handler_stub`).
///
/// Every method is the integer operation it wraps, inlined, so a depth read
/// or compare on the dispatch loop's paths costs what the `usize` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(transparent)]
pub(crate) struct Depth(usize);

impl Depth {
    /// The empty stack's depth.
    pub(crate) const BASE: Depth = Depth(0);

    /// The depth of a stack whose top is `bytes` above its base. Only the
    /// depth accessors call it: `ExecutionState`'s and each continuation
    /// snapshot's.
    #[inline(always)]
    pub(crate) const fn of_bytes(bytes: usize) -> Depth {
        Depth(bytes)
    }

    /// The byte offset this depth is, which the register stack cuts and
    /// copies at.
    #[inline(always)]
    pub(crate) const fn bytes(self) -> usize {
        self.0
    }

    /// Move a depth recorded against one stack onto another: `self` is at
    /// `from` on that stack or above it, and the same place is as far above
    /// `to` on this one.
    #[inline(always)]
    pub(crate) fn relocate(self, from: Depth, to: Depth) -> Depth {
        debug_assert!(self >= from, "a depth below the region it is moved with");
        Depth(to.0 + (self.0 - from.0))
    }
}
