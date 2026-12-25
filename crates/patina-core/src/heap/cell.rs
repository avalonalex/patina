//! The cell a [`SharedHeap`](super::SharedHeap) points to, and who reaches
//! the heap in it (5e.2, #1057; T2-13a (a) on #1053).
//!
//! The handle owns the heap, and everything but a collection, and a
//! teardown, works through a shared one: an allocation, a store and every
//! table the heap keeps take `&Heap`. So the cell answers three kinds of
//! access:
//!
//! - **A borrow** ([`HeapCell::borrow`]), for whoever holds the handle, a
//!   host among them. It is counted, in every build: a collection that
//!   meets one panics rather than free what it may be reading.
//! - **A reach** ([`HeapCell::reach`]), a plain reference that nothing
//!   counts. It is `unsafe`: its holder vouches that nothing collects while
//!   it lives. A [`Cx`](crate::Cx) vouches for its whole extent, so that
//!   what it reads, allocates and stores pays for no count.
//! - **The heap whole** (`HeapCell::exclusive`), `&mut Heap`, which means
//!   "may collect, sweep or tear down". Core's own: the
//!   [`GcDriver`](crate::GcDriver) takes it at a collection, and
//!   [`teardown`](super::teardown) when the heap's owner is dropped.

use super::{GC_CHECK, Heap};
use std::cell::{Cell, UnsafeCell};
use std::ops::{Deref, DerefMut};

/// What [`HeapCell::borrows`] holds while the heap is taken whole.
const TAKEN: usize = usize::MAX;

/// The cell a [`SharedHeap`](super::SharedHeap) points to. A function that
/// borrows the heap for a call takes `&HeapCell`, to which a `&SharedHeap`
/// coerces. See the [module docs](self). Raw: outside the embedding API's
/// promise.
pub struct HeapCell {
    /// The [`HeapRef`]s alive, or [`TAKEN`].
    borrows: Cell<usize>,
    heap: UnsafeCell<Heap>,
}

impl HeapCell {
    pub(super) fn new(heap: Heap) -> Self {
        Self {
            borrows: Cell::new(0),
            heap: UnsafeCell::new(heap),
        }
    }

    /// The heap, borrowed. Any number may be alive at once, and an
    /// allocation or a store goes through one; a collection may not begin
    /// while one is, so it is not held across a call that evaluates.
    ///
    /// # Panics
    ///
    /// Inside a collection, which has the heap whole.
    #[inline(always)]
    #[track_caller]
    pub fn borrow(&self) -> HeapRef<'_> {
        match self.try_borrow() {
            Some(heap) => heap,
            None => taken(),
        }
    }

    /// [`HeapCell::borrow`], or `None` inside a collection.
    #[inline(always)]
    pub fn try_borrow(&self) -> Option<HeapRef<'_>> {
        let borrows = self.borrows.get().wrapping_add(1);
        // `TAKEN` wraps to 0. A count one short of it would take that many
        // guards leaked, each by a `mem::forget`: refused as a `RefCell`
        // refuses its own overflow.
        if borrows.wrapping_add(1) <= 1 {
            std::hint::cold_path();
            return None;
        }
        self.borrows.set(borrows);
        Some(HeapRef { cell: self })
    }

    /// Whether a borrow is alive, or a collection has the heap whole: for a
    /// test that nothing holds the heap where the program's code runs.
    pub fn is_borrowed(&self) -> bool {
        self.borrows.get() != 0
    }

    /// The heap, by a reference that nothing counts: for a context, and for
    /// a machine that reads a word or two between its safe points.
    ///
    /// # Safety
    ///
    /// Nothing takes the heap whole while the reference lives, or has it
    /// now: no collection runs, and no teardown. A check build asserts the
    /// second half.
    #[inline(always)]
    #[track_caller]
    pub unsafe fn reach(&self) -> &Heap {
        if GC_CHECK && self.borrows.get() == TAKEN {
            taken();
        }
        // SAFETY: the caller's contract, so no `&mut Heap` is alive or
        // comes to be while this is.
        unsafe { &*self.heap.get() }
    }

    /// The heap whole, for a collection.
    ///
    /// # Panics
    ///
    /// If a borrow is alive.
    ///
    /// # Safety
    ///
    /// No reference [`HeapCell::reach`] answered is alive, nor comes to be
    /// while the guard is. A check build asserts that no context is, which
    /// is what holds nearly all of them.
    #[inline]
    #[track_caller]
    pub(crate) unsafe fn exclusive(&self) -> HeapMut<'_> {
        // SAFETY: the caller's contract is the same.
        match unsafe { self.try_exclusive() } {
            Some(heap) => heap,
            None => borrowed(),
        }
    }

    /// [`HeapCell::exclusive`], or `None` if a borrow is alive.
    ///
    /// # Safety
    ///
    /// As [`HeapCell::exclusive`]'s.
    #[inline]
    #[track_caller]
    pub(crate) unsafe fn try_exclusive(&self) -> Option<HeapMut<'_>> {
        if self.borrows.get() != 0 {
            return None;
        }
        self.borrows.set(TAKEN);
        let heap = HeapMut { cell: self };
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        assert_eq!(
            heap.mutator().live_cx(),
            0,
            "the heap is taken whole while a context over it is alive (#703, #1057)"
        );
        Some(heap)
    }

    /// The heap whole, for a test of core's that collects, or that lends a
    /// `&mut Heap` to a helper. It panics where a context is alive, as
    /// [`HeapCell::exclusive`] does, and tests hold no other reach.
    #[cfg(test)]
    #[track_caller]
    pub(crate) fn borrow_mut(&self) -> HeapMut<'_> {
        // SAFETY: a unit test's, which the check builds they run as hold to
        // it, as this says.
        unsafe { self.exclusive() }
    }
}

impl std::fmt::Debug for HeapCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HeapCell")
    }
}

/// The heap, borrowed: what [`HeapCell::borrow`] answers. Raw, as
/// [`HeapCell`] is.
#[must_use = "the borrow lasts as long as this does"]
pub struct HeapRef<'h> {
    cell: &'h HeapCell,
}

impl Deref for HeapRef<'_> {
    type Target = Heap;

    #[inline(always)]
    fn deref(&self) -> &Heap {
        // SAFETY: counted, so `try_exclusive` answers no `&mut Heap` while
        // this guard is alive, and none was when it was made.
        unsafe { &*self.cell.heap.get() }
    }
}

impl Drop for HeapRef<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        self.cell.borrows.set(self.cell.borrows.get() - 1);
    }
}

/// The heap whole: what a collection holds.
pub(crate) struct HeapMut<'h> {
    cell: &'h HeapCell,
}

impl Deref for HeapMut<'_> {
    type Target = Heap;

    #[inline(always)]
    fn deref(&self) -> &Heap {
        // SAFETY: the one access there is, by the count and by
        // `HeapCell::exclusive`'s contract.
        unsafe { &*self.cell.heap.get() }
    }
}

impl DerefMut for HeapMut<'_> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Heap {
        // SAFETY: as `deref`'s, and through this guard's own `&mut`.
        unsafe { &mut *self.cell.heap.get() }
    }
}

impl Drop for HeapMut<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        self.cell.borrows.set(0);
    }
}

#[cold]
#[inline(never)]
#[track_caller]
fn taken() -> ! {
    panic!("the heap is borrowed inside a collection of it, which has it whole")
}

#[cold]
#[inline(never)]
#[track_caller]
fn borrowed() -> ! {
    panic!(
        "a collection began while the heap is borrowed: a `HeapCell::borrow` is held across a \
         call that evaluates"
    )
}

#[cfg(test)]
mod tests {
    use super::super::new_shared_heap;
    use crate::{NoGcScope, TaggedValue};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// Any number of borrows, each good for an allocation and a store, and
    /// the heap whole once the last is gone, however it went.
    #[test]
    fn borrows_are_counted_until_the_last_drops() {
        let shared = new_shared_heap();
        let one = shared.borrow();
        let pair = one.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let two = shared.borrow();
        two.set_car(pair, TaggedValue::fixnum(2));
        assert_eq!(one.car(pair), TaggedValue::fixnum(2));
        // SAFETY: nothing here reaches the heap uncounted.
        assert!(unsafe { shared.try_exclusive() }.is_none());
        drop(one);
        // SAFETY: as above.
        assert!(unsafe { shared.try_exclusive() }.is_none());
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            let _held = two;
            panic!("the guard drops as this unwinds");
        }));
        assert!(unwound.is_err());
        // SAFETY: as above.
        let mut whole = unsafe { shared.try_exclusive() }.expect("no borrow is left");
        assert_eq!(whole.car(pair), TaggedValue::fixnum(2));
        whole.finalize_queued();
    }

    /// A collection that meets a borrow panics, and leaves the borrow good.
    #[test]
    #[should_panic(expected = "a collection began while the heap is borrowed")]
    fn a_collection_refuses_a_borrowed_heap() {
        let shared = new_shared_heap();
        let _held = shared.borrow();
        let _whole = shared.borrow_mut();
    }

    /// Whoever asks inside a collection is refused, by either way in, and
    /// the heap is free again once it ends.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    fn a_borrow_is_refused_inside_a_collection() {
        let shared = new_shared_heap();
        let whole = shared.borrow_mut();
        assert!(shared.try_borrow().is_none());
        assert!(catch_unwind(AssertUnwindSafe(|| drop(shared.borrow()))).is_err());
        // SAFETY: nothing is read: a check build refuses it.
        let reached = catch_unwind(AssertUnwindSafe(|| unsafe {
            shared.reach();
        }));
        assert!(reached.is_err(), "a reach into a heap taken whole");
        drop(whole);
        assert!(shared.try_borrow().is_some());
    }

    /// A context counts no borrow, so the cell cannot see one: a check build
    /// refuses the heap whole beneath one, whose reads stay good.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "while a context over it is alive")]
    fn the_heap_is_never_whole_beneath_a_context() {
        let shared = new_shared_heap();
        NoGcScope::with_cx(&shared, |_| drop(shared.borrow_mut()));
    }
}
