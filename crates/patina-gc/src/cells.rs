//! The cells the spaces keep their state in (5a.5, #1053), and the
//! `Mutator`'s owner-only words (`mutator.rs`, 5a.3): a `Cell` in the plain
//! build, and under `threaded` an atomic of the same size and alignment
//! read and written relaxed, with the `Cell`'s methods, so a structure's
//! layout is the same in either build. [`Guarded`] is the one piece of state
//! behind a lock: a `RefCell`, and a `Mutex` under `threaded`
//! (`PRD/GC_PRD.md` §18.1: "the block pool behind an uncontended mutex").
//! No lane runs the threaded build before stage 9, and `--all-features`
//! clippy lints it.

#[cfg(not(feature = "threaded"))]
mod plain {
    pub type U8 = std::cell::Cell<u8>;
    pub type U16 = std::cell::Cell<u16>;
    pub type U32 = std::cell::Cell<u32>;
    pub type Usize = std::cell::Cell<usize>;
    pub type I32 = std::cell::Cell<i32>;
    pub type Bool = std::cell::Cell<bool>;
    pub type Ptr<T> = std::cell::Cell<*mut T>;
}
#[cfg(not(feature = "threaded"))]
pub(crate) use plain::{Bool, I32, Ptr, U8, U16, U32, Usize};

#[cfg(feature = "threaded")]
mod atomic {
    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, AtomicUsize, Ordering};

    macro_rules! cell {
        ($name:ident, $atomic:ty, $t:ty) => {
            #[derive(Debug, Default)]
            #[repr(transparent)]
            pub struct $name($atomic);

            const _: () = {
                assert!(size_of::<$atomic>() == size_of::<$t>());
                assert!(align_of::<$atomic>() == align_of::<$t>());
            };

            impl $name {
                #[inline(always)]
                pub fn get(&self) -> $t {
                    self.0.load(Ordering::Relaxed)
                }

                #[inline(always)]
                pub fn set(&self, value: $t) {
                    self.0.store(value, Ordering::Relaxed);
                }
            }
        };
    }

    cell!(U8, AtomicU8, u8);
    cell!(U16, AtomicU16, u16);
    cell!(U32, AtomicU32, u32);
    cell!(Usize, AtomicUsize, usize);
    cell!(Bool, AtomicBool, bool);

    impl Bool {
        /// `Cell::replace`: one swap.
        #[inline(always)]
        pub fn replace(&self, value: bool) -> bool {
            self.0.swap(value, Ordering::Relaxed)
        }
    }

    pub use reserved::{I32, Ptr};

    /// The types of the `Mutator`'s reserved words, whose accessors nothing
    /// calls until each word's stage takes it up.
    #[allow(
        dead_code,
        reason = "the reserved words' accessors, used as each word's stage takes it up"
    )]
    mod reserved {
        use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};

        cell!(I32, AtomicI32, i32);

        #[derive(Debug)]
        #[repr(transparent)]
        pub struct Ptr<T>(AtomicPtr<T>);

        impl<T> Ptr<T> {
            pub const fn new(value: *mut T) -> Self {
                Self(AtomicPtr::new(value))
            }

            #[inline(always)]
            pub fn get(&self) -> *mut T {
                self.0.load(Ordering::Relaxed)
            }

            #[inline(always)]
            pub fn set(&self, value: *mut T) {
                self.0.store(value, Ordering::Relaxed);
            }
        }
    }
}
#[cfg(feature = "threaded")]
pub(crate) use atomic::{Bool, I32, Ptr, U8, U16, U32, Usize};

/// State reached under a lock: a `RefCell` in the plain build, where a
/// nested access panics, and a `Mutex` under `threaded`, where it would
/// wait on itself; so the plain build is where a nested one is found.
#[derive(Debug)]
pub(crate) struct Guarded<T> {
    #[cfg(not(feature = "threaded"))]
    inner: std::cell::RefCell<T>,
    #[cfg(feature = "threaded")]
    inner: std::sync::Mutex<T>,
}

impl<T: Default> Default for Guarded<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T> Guarded<T> {
    pub(crate) fn new(value: T) -> Self {
        Self {
            #[cfg(not(feature = "threaded"))]
            inner: std::cell::RefCell::new(value),
            #[cfg(feature = "threaded")]
            inner: std::sync::Mutex::new(value),
        }
    }

    /// Run `f` on the state, holding it for the call alone.
    #[inline]
    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        #[cfg(not(feature = "threaded"))]
        let mut state = self.inner.borrow_mut();
        // A panic while the lock was held left the state as the panicking
        // call made it, which the plain build's `RefCell` would hand on too.
        #[cfg(feature = "threaded")]
        let mut state = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut state)
    }
}
