//! The one wrapper every table a heap keeps in Rust takes where it is
//! reached outside the heap's borrow (#687, addition C3; `PRD/GC_PRD.md`
//! §18.2, rule 9, and §18.6): [`HeapTable`].
//!
//! Each heap has tables that Rust owns and more than one owner reaches: this
//! crate's root set ([`RootSet`](crate::RootSet)), and the embedder's own
//! (core's list is on its `heap::table` re-export). Under N carriers each
//! needs a lock. Behind one wrapper from the start, that is one change in
//! one place, not a hunt through every table for the cells it picked.
//!
//! Core's until 5a.3 (#1053), which moved it here with the root set that
//! holds one; core re-exports it at the path it had
//! (`patina_core::heap::table::HeapTable`), and keeps its `Trace`.

#[cfg(not(feature = "threaded"))]
use std::cell::{RefCell, RefMut};
#[cfg(feature = "threaded")]
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A table the heap keeps in Rust, behind the wrapper every such table takes:
/// plain in the default build, and the one place a `threaded` build puts a
/// lock (`PRD/GC_PRD.md` §18.2, rule 9).
///
/// Access is scoped to a closure and hands out nothing that holds the table
/// (except [`Self::get_mut`], which needs the table's exclusive borrow, so no
/// access can be open and nothing else can reach the table while its answer
/// lives), so a lock could never be held across a safe point, a callback or
/// a return to Scheme. Code that runs someone else's — a provider's `ready`,
/// the drop of what an entry held — runs it after the access ends.
///
/// One access at a time: an access inside another panics, a read inside a
/// read as well. A `RefCell` would allow that read and a lock would deadlock
/// on it, so the default build fails where a threaded one would hang.
///
/// Under `threaded` the table is behind a `Mutex` (#711): the lock body only,
/// which no lane runs before stage 9. An access waits for one another
/// carrier holds; the default build's panic is what finds a nested one.
#[derive(Default)]
pub struct HeapTable<T> {
    #[cfg(not(feature = "threaded"))]
    state: RefCell<T>,
    #[cfg(feature = "threaded")]
    state: Mutex<T>,
}

/// Opaque: a table's contents are read through an access, which a `Debug` of
/// the heap that holds it must not begin.
impl<T> std::fmt::Debug for HeapTable<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HeapTable")
    }
}

impl<T> HeapTable<T> {
    pub const fn new(state: T) -> Self {
        Self {
            #[cfg(not(feature = "threaded"))]
            state: RefCell::new(state),
            #[cfg(feature = "threaded")]
            state: Mutex::new(state),
        }
    }

    /// Read the table for the length of `f`.
    #[inline]
    #[track_caller]
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&self.access())
    }

    /// Read the table for the length of `f` without marking it borrowed,
    /// in the default build: for the port table's read on every port
    /// operation, where marking and unmarking the borrow cost 5 of its 15
    /// instructions (#818), and the host payload table's closure read on
    /// every tree-walker call (`HostPayloadTable::closure`, #990) and its
    /// read of any kind in marking (`HostPayloadTable::clone_out`), which
    /// clone `Rc`s out. An access open when it starts panics, as
    /// [`Self::with`]'s does; a threaded build takes the lock.
    ///
    /// Public for core's calls across the crate boundary (5a.3 on #1053),
    /// and hidden: it is an `unsafe fn`, so no safe crate can misuse it.
    ///
    /// # Safety
    ///
    /// `f` must not access this table, nor run anything that can: it may
    /// read and clone out of the table and nothing else. No access can then
    /// begin while it runs, which is what marking the borrow would refuse.
    #[doc(hidden)]
    #[inline]
    #[track_caller]
    pub unsafe fn with_unguarded<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        #[cfg(not(feature = "threaded"))]
        {
            // SAFETY: the caller's contract: no access begins while `f`
            // runs, so nothing changes the table under the reference.
            match unsafe { self.state.try_borrow_unguarded() } {
                Ok(state) => f(state),
                Err(_) => nested_access(),
            }
        }
        #[cfg(feature = "threaded")]
        {
            f(&self.access())
        }
    }

    /// Change the table for the length of `f`.
    #[inline]
    #[track_caller]
    pub fn with_mut<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        f(&mut self.access())
    }

    /// The table's state, through the exclusive borrow that proves no
    /// access is open: no check, and no lock. For a holder that owns its
    /// table outright (`MutatorSet::mutators`, 5a.3).
    #[inline]
    pub fn get_mut(&mut self) -> &mut T {
        #[cfg(not(feature = "threaded"))]
        {
            self.state.get_mut()
        }
        #[cfg(feature = "threaded")]
        {
            self.state.get_mut().unwrap_or_else(PoisonError::into_inner)
        }
    }

    #[cfg(feature = "threaded")]
    #[inline]
    #[track_caller]
    fn access(&self) -> MutexGuard<'_, T> {
        // A panic inside an access leaves the table as it was written, as
        // the default build's `RefCell` does.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(not(feature = "threaded"))]
    #[inline]
    #[track_caller]
    fn access(&self) -> RefMut<'_, T> {
        match self.state.try_borrow_mut() {
            Ok(state) => state,
            Err(_) => nested_access(),
        }
    }
}

/// An access begun while another is open.
#[cfg(not(feature = "threaded"))]
#[cold]
#[inline(never)]
#[track_caller]
fn nested_access() -> ! {
    panic!(
        "a heap table accessed while an access to it is open: under a lock this nested access \
         would deadlock (#687)"
    )
}

#[cfg(test)]
mod tests {
    use super::HeapTable;

    #[test]
    fn an_access_reads_and_changes_the_table() {
        let table = HeapTable::new(vec![1, 2]);
        table.with_mut(|list| list.push(3));
        assert_eq!(table.with(|list| list.iter().sum::<i32>()), 6);
    }

    // The default build's: under `threaded`, a nested access waits on the
    // lock its own access holds.
    #[cfg(not(feature = "threaded"))]
    #[test]
    #[should_panic(expected = "accessed while an access to it is open")]
    fn a_read_inside_a_read_panics() {
        let table = HeapTable::new(0);
        table.with(|_| table.with(|_| ()));
    }

    // The default build's: under `threaded`, a nested access waits on the
    // lock its own access holds.
    #[cfg(not(feature = "threaded"))]
    #[test]
    #[should_panic(expected = "accessed while an access to it is open")]
    fn a_change_inside_a_read_panics() {
        let table = HeapTable::new(0);
        table.with(|_| table.with_mut(|n| *n += 1));
    }

    /// What the exclusive borrow writes, an access reads, and it leaves
    /// no access open behind it.
    #[test]
    fn get_mut_reaches_the_state_and_an_access_sees_it() {
        let mut table = HeapTable::new(vec![1]);
        table.get_mut().push(2);
        assert_eq!(table.with(|list| list.clone()), [1, 2]);
        table.with_mut(|list| list.push(3));
        assert_eq!(table.get_mut().len(), 3);
    }

    #[test]
    fn an_access_after_another_ends_is_fine() {
        let table = HeapTable::new(0);
        table.with_mut(|n| *n += 1);
        table.with_mut(|n| *n += 1);
        assert_eq!(table.with(|n| *n), 2);
    }

    /// An unguarded read reads the table, what was last written to it, and
    /// leaves no access open behind it: a change after it is fine.
    #[test]
    fn an_unguarded_read_reads_the_table() {
        let table = HeapTable::new(vec![1, 2]);
        table.with_mut(|list| list.push(3));
        // SAFETY: the closure reads the table and nothing else.
        let sum = unsafe { table.with_unguarded(|list| list.iter().sum::<i32>()) };
        assert_eq!(sum, 6);
        table.with_mut(|list| list.push(4));
        // SAFETY: as above.
        assert_eq!(unsafe { table.with_unguarded(Vec::len) }, 4);
    }

    // The default build's: under `threaded`, the unguarded read takes the
    // lock, and a nested access waits on it.
    /// An unguarded read begun inside an access panics, as a guarded one
    /// does: what it skips is marking its own borrow, not the check for
    /// another's.
    #[cfg(not(feature = "threaded"))]
    #[test]
    #[should_panic(expected = "accessed while an access to it is open")]
    fn an_unguarded_read_inside_an_access_panics() {
        let table = HeapTable::new(0);
        table.with_mut(|_| {
            // SAFETY: the closure reads the table and nothing else; the
            // access open around it is what the read must refuse.
            unsafe { table.with_unguarded(|n| *n) }
        });
    }
}
