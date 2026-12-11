//! The root provider a crate that forbids unsafe code registers what it owns
//! through (Q3 (a) on #1053): [`WeakRoots`], core's adapter, which carries
//! the `unsafe impl RootProvider<CoreModel>` so that the registrant keeps
//! none. The runtime's library registry is its one user
//! (`LibraryRegistry::register_roots`); `patina-runtime` stays
//! `#![forbid(unsafe_code)]` (`PRD/GC_PRD.md` §11.3, #698).

use std::cell::RefCell;
use std::fmt;
use std::rc::{Rc, Weak};

use super::gc::{DynSlotVisitor, RootPass, RootProvider};
use super::layouts::CoreModel;
use super::trace::Trace;

/// A registered root provider over a `RefCell` its registrant owns (the
/// library registry). It holds the cell weakly, so it keeps nothing alive,
/// and a dropped `T` reports nothing. It is not ready while `T` is borrowed
/// mutably (a library load), so a collection waits for the borrow to end.
///
/// What it reports is what `T`'s [`Trace`] reports, so its completeness
/// rests on that trace, a safe trait (the provider contract's first two
/// clauses): a derived one takes every field apart by name (#686). Whether
/// `Trace` becomes an unsafe trait goes with stage 5b (decision 13 on
/// #1053).
///
/// Register it with the heap's root set, and keep the token for as long as
/// `T` should be traced:
/// `heap.root_set().register(Box::new(WeakRoots::new(&registry)))`.
pub struct WeakRoots<T: Trace + 'static>(Weak<RefCell<T>>);

impl<T: Trace + 'static> WeakRoots<T> {
    /// A provider over `of`, which it holds weakly.
    pub fn new(of: &Rc<RefCell<T>>) -> Self {
        Self(Rc::downgrade(of))
    }
}

// SAFETY: it reports exactly what `T`'s `Trace` reports, which is meant to
// be every value `T` holds (completeness rests on that trace, a safe trait:
// the contract's first two clauses, and decision 13 on #1053, which defers
// an unsafe `Trace` to stage 5b). A word that trace forges is a logic error,
// not undefined behaviour, until stage 5b: the marker bounds-checks every
// index it reads (`MarkBits::set`, the arenas, `check_reached`). It lends the visitor to that trace only and
// keeps nothing of it; `ready` answers false while `T` is mutably borrowed,
// so the shared borrow held across the reports succeeds and nothing mutates
// `T` during them.
unsafe impl<T: Trace + 'static> RootProvider<CoreModel> for WeakRoots<T> {
    fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
        if let Some(of) = self.0.upgrade() {
            let of = of
                .try_borrow()
                .expect("a collection asks a registered provider whether it is ready first");
            Trace::trace(&*of, visitor);
        }
    }

    fn ready(&self) -> bool {
        self.0.upgrade().is_none_or(|of| of.try_borrow().is_ok())
    }
}

impl<T: Trace + 'static> fmt::Debug for WeakRoots<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = if self.0.strong_count() == 0 {
            "dropped"
        } else {
            "live"
        };
        write!(f, "WeakRoots({state})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::Heap;
    use crate::heap::gc::{Collector, MarkSweepCollector};
    use crate::tagged_value::TaggedValue;

    /// Not ready while what it watches is borrowed mutably, ready once the
    /// borrow ends, under a shared borrow, and once what it watches drops.
    #[test]
    fn not_ready_while_mutably_borrowed_ready_after_and_after_drop() {
        let of = Rc::new(RefCell::new(vec![TaggedValue::fixnum(1)]));
        let roots = WeakRoots::new(&of);
        assert!(roots.ready());
        {
            let _load = of.borrow_mut();
            assert!(!roots.ready(), "a load holds it");
        }
        assert!(roots.ready());
        {
            let _read = of.borrow();
            assert!(roots.ready(), "a shared borrow leaves it readable");
        }
        assert_eq!(format!("{roots:?}"), "WeakRoots(live)");
        drop(of);
        assert!(roots.ready(), "a dropped `T` has nothing to wait for");
        assert_eq!(format!("{roots:?}"), "WeakRoots(dropped)");
    }

    /// Registered with the heap, it keeps what `T`'s trace reports through
    /// every collection, and nothing once `T` drops, though its token is
    /// still held: it holds `T` weakly.
    #[test]
    fn reports_what_its_trace_reports_and_nothing_once_dropped() {
        let mut heap = Heap::new();
        let first = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let second = heap.alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);
        let of = Rc::new(RefCell::new(vec![first, second]));
        let _token = heap.root_set().register(Box::new(WeakRoots::new(&of)));

        let stats = MarkSweepCollector::new().collect(&mut heap, &[]);
        assert_eq!(stats.last_marked.pairs, 2);
        assert!(heap.free_pairs.is_empty());
        assert_eq!(heap.car(second), TaggedValue::fixnum(2));

        of.borrow_mut().pop();
        let stats = MarkSweepCollector::new().collect(&mut heap, &[]);
        assert_eq!(stats.last_swept.pairs, 1, "what `T` no longer holds goes");
        assert_eq!(heap.free_pairs, vec![second.heap_index()]);

        drop(of);
        let stats = MarkSweepCollector::new().collect(&mut heap, &[]);
        assert_eq!(stats.last_swept.pairs, 1, "a dropped `T` reports nothing");
        assert_eq!(
            heap.free_pairs,
            vec![second.heap_index(), first.heap_index()]
        );
    }
}
