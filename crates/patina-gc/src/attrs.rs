//! `GcAttrs`: what a heap's collector asks of the code that runs against it
//! (#699; `PRD/GC_PRD.md` §14, additions C1 and C10). Moved from core with
//! the collector's contract (5a.3, #1053); core re-exports every name here
//! at its old paths.
//!
//! A JIT's emitters switch on these values when they compile, and the
//! interpreter's inline fast paths are generated from the same values.
//! **A heap's attributes are fixed for its life** (§9), so no body runs
//! under a policy it was not compiled for.
//!
//! **Today's collector** is non-moving and whole-heap, with no barrier, and
//! compiled code allocates through the runtime. Its attributes are
//! [`GcAttrs::non_moving`]'s, or, behind the switch of stage 7a (#1492),
//! [`GcAttrs::generational`]'s, with the barrier.
//!
//! **Arms no heap constructs yet.** [`BarrierKind::Card`] waits for stage
//! 7 and [`BarrierKind::Call`] for stage 6, which fix their operands; they
//! are here so that the emitters match every arm from the start.
//!
//! **A field still to come.** §14 also lists `helpers`, the runtime helpers'
//! classes, which arrives with stage 6.

use crate::mutator::Mutator;
use crate::{Address, LayoutTable, Word};

/// A heap's collector attributes, fixed for its life.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GcAttrs {
    /// How code allocates inline.
    pub alloc: AllocAttrs,
    /// The write barrier stores emit.
    pub barrier: BarrierKind,
    /// The bit that tells a heap value from an immediate, which a barrier
    /// tests to skip immediates.
    /// `Some(2)` in `PRD/GC_PRD.md` §5's encoding (5f.3, #1058), and `None`
    /// for a model whose values no single bit tells apart.
    pub value_filter_bit: Option<u8>,
    /// How code polls.
    pub poll: PollKind,
    /// The stack watermark, a return barrier (§11.1).
    pub watermark: WatermarkKind,
    /// How a store publishes what it makes reachable to another carrier
    /// (§18.2 rule 4).
    /// - It is read only under `threaded`.
    /// - It is `None` until stage 6's spike chooses the mechanism.
    /// - Reserved now (C1, C10), so that adding it later breaks no ABI.
    pub publication: Option<Publication>,
    /// Whether the collector may move an object.
    pub can_move: bool,
    /// Whether the collector takes pins ([`PinToken`](crate::PinToken)).
    /// A heap that moves nothing has nothing to pin.
    pub can_pin: bool,
    /// Whether an initializing store needs the barrier. False for every
    /// configuration §14 ships.
    pub initializing_stores_need_barrier: bool,
    /// The heap's layout table (5a.4), which a JIT's allocation and trace
    /// paths read: the heap's model's. `GcAttrs`' equality compares the
    /// table by value.
    pub layout: &'static LayoutTable,
}

/// How code allocates inline.
#[repr(C, u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocAttrs {
    /// No inline allocation: the heap allocates only through the runtime.
    Runtime,
    /// Bump allocation from the `Mutator`'s buffer (§8), in granules, up to
    /// `max_inline` bytes.
    BumpPointer {
        ap_off: u16,
        limit_off: u16,
        granule: u16,
        max_inline: u16,
    },
}

/// The write barrier stores emit (§10).
#[repr(C, u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarrierKind {
    /// No barrier: a heap that is not generational, for its whole life.
    None,
    /// Pre-write field logging at granule granularity (§10).
    GranuleLog {
        bias_off: u16,
        shift: u8,
        log_bit: u8,
        cur_off: u16,
        soft_off: u16,
        pending_off: u16,
        limit_off: u16,
    },
    /// Card marking, §10's runner-up (K2). Never constructed before stage
    /// 7, which gives `table_off` a `Mutator` word.
    Card { shift: u8, table_off: u16 },
    /// An out-of-line `Leaf` call, the fallback that frozen attributes keep
    /// (decision 24). Never constructed before stage 6, which fixes its
    /// signature.
    Call(BarrierCall),
}

/// A barrier's out-of-line slow path. `repr(transparent)`, so a JIT reads
/// it as a bare code address. Equal by address: two copies of one function
/// may compare unequal, and two merged functions equal; a false "unequal"
/// makes a body's install refuse it, which errs safe. The signature is
/// provisional until stage 6.
#[repr(transparent)]
#[derive(Clone, Copy, Debug)]
pub struct BarrierCall(pub unsafe extern "C" fn(m: *const Mutator, slot: Address, value: Word));

impl PartialEq for BarrierCall {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

impl Eq for BarrierCall {}

/// How code polls (§12).
#[repr(C, u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollKind {
    /// A frame entry compares the stack top against `reg_limit`, which a
    /// post zeroes. The stack check and the poll are one compare.
    LimitFold { limit_off: u16 },
    /// As `LimitFold`, and every poll site also counts `ticks` down, for
    /// SRFI 18's deterministic scheduler.
    Tick { ticks_off: u16, limit_off: u16 },
}

/// The stack watermark (§11.1).
#[repr(C, u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatermarkKind {
    /// None: a heap with no minors.
    None,
    /// A return barrier below the frames a minor scanned.
    ReturnBarrier {
        trampoline: usize,
        link_flag_bit: u8,
        stride: u16,
    },
}

/// How a store publishes an object to another carrier (§18.2 rule 4).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publication {
    FenceAtAllocation,
    ReleaseOnHeapStore,
    FenceOnHeapStore,
}

impl GcAttrs {
    /// Today's collector, over the kinds of `layout`: non-moving and
    /// whole-heap, no barrier, no inline allocation, and a poll on
    /// `reg_limit`.
    pub const fn non_moving(layout: &'static LayoutTable) -> GcAttrs {
        GcAttrs {
            alloc: AllocAttrs::Runtime,
            barrier: BarrierKind::None,
            value_filter_bit: Some(2),
            poll: PollKind::LimitFold {
                limit_off: Mutator::REG_LIMIT_OFFSET,
            },
            watermark: WatermarkKind::None,
            publication: None,
            can_move: false,
            can_pin: false,
            initializing_stores_need_barrier: false,
            layout,
        }
    }

    /// [`Self::non_moving`], of a heap that logs the stores into its old
    /// objects ([`crate::space::log`], 7a). No code reads the offsets of the
    /// store buffer's words yet: compiled code runs on no heap with a barrier.
    pub const fn generational(layout: &'static LayoutTable) -> GcAttrs {
        GcAttrs {
            barrier: BarrierKind::GranuleLog {
                bias_off: Mutator::META_BIAS_OFFSET,
                shift: 4,
                log_bit: 6,
                cur_off: Mutator::REMSET_CUR_OFFSET,
                soft_off: Mutator::REMSET_SOFT_OFFSET,
                pending_off: Mutator::PENDING_OFFSET,
                limit_off: Mutator::REG_LIMIT_OFFSET,
            },
            ..Self::non_moving(layout)
        }
    }
}

// The shape a JIT will read (§14), pinned until stage 6 freezes it, so a
// change to it is seen. `Option<u8>` and `Option<Publication>` have no
// layout the language guarantees, so a toolchain bump may have to re-pin.
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<GcAttrs>() == 88 && align_of::<GcAttrs>() == 8);
    assert!(offset_of!(GcAttrs, layout) == 80);
    assert!(size_of::<BarrierKind>() == 24);
    assert!(size_of::<BarrierCall>() == size_of::<usize>());
};

#[cfg(test)]
mod tests {
    use super::{BarrierCall, GcAttrs, PollKind};
    use crate::{Address, LayoutTable, Mutator, Word};

    #[test]
    fn the_heap_polls_the_word_a_post_zeroes() {
        assert_eq!(
            GcAttrs::non_moving(&LayoutTable::EMPTY).poll,
            PollKind::LimitFold { limit_off: 0x30 }
        );
        assert_eq!(Mutator::REG_LIMIT_OFFSET, 0x30);
    }

    unsafe extern "C" fn first(_m: *const Mutator, _slot: Address, _value: Word) {
        std::hint::black_box(1u8);
    }

    unsafe extern "C" fn second(_m: *const Mutator, _slot: Address, _value: Word) {
        std::hint::black_box(2u8);
    }

    /// A copy is equal to its original, and two functions with different
    /// bodies are unequal.
    #[test]
    fn barrier_calls_are_equal_by_address() {
        let a = BarrierCall(first);
        let b = a;
        assert_eq!(a, b);
        assert_ne!(a, BarrierCall(second));
    }
}
