//! A value where it lives, as the collector's slot (5a.12a, D3 on #1053).
//!
//! Root storage that a provider reports as slots (a link table's entries,
//! the literal pool's, the VM's registers) holds [`ValueSlot`]s: a
//! `patina_gc::HeapSlot` of its own, read and written as a [`TaggedValue`].
//! Its [`Trace`] lends the visitor the slot itself, at its address, in both
//! builds, so a visitor that moves the value writes where it lives. Until
//! 5a.12a such storage was a `Cell<TaggedValue>` cast to a slot, a cast
//! the plain build alone had, since in the threaded one a cell and an
//! atomic slot's accesses must never mix; its PR 4 deleted the cast.

use crate::heap::gc::SlotVisitor;
use crate::heap::trace::Trace;
use crate::tagged_value::TaggedValue;
use patina_gc::HeapSlot;

/// One value, in a slot the collector may read and rewrite: `Cell`'s
/// `new`, `get`, `set` and `replace`, over a `HeapSlot`. Eight bytes,
/// `repr(transparent)`, so a run of them is a run of slots.
///
/// The slot is lent only to a visitor, through [`Trace`]; nothing else in
/// core or outside it reaches it, so every word it holds is a value's
/// ([`ValueSlot::new`], [`ValueSlot::set`]) or the word a visitor left in
/// it under its contract's first clause: the word it held, or the same
/// object's. That is what [`ValueSlot::get`] reads back as a value.
#[repr(transparent)]
pub struct ValueSlot(HeapSlot);

const _: () = assert!(size_of::<ValueSlot>() == size_of::<TaggedValue>());

impl ValueSlot {
    /// A slot holding `value`.
    #[inline(always)]
    pub fn new(value: TaggedValue) -> Self {
        Self(HeapSlot::new(value.to_word()))
    }

    /// The value this slot holds.
    #[inline(always)]
    pub fn get(&self) -> TaggedValue {
        // SAFETY: the word is a value's or one a visitor left under its
        // contract's first clause (the type's comment): one core made.
        unsafe { TaggedValue::from_word(self.0.load()) }
    }

    /// Hold `value` in this slot.
    #[inline(always)]
    pub fn set(&self, value: TaggedValue) {
        self.0.store(value.to_word());
    }

    /// Hold `value` in this slot, and answer the value it held.
    #[inline(always)]
    pub fn replace(&self, value: TaggedValue) -> TaggedValue {
        let old = self.get();
        self.set(value);
        old
    }

    /// The values `values` as a run of slots, at their addresses, for as
    /// long as they are borrowed: a capture's copy of the frames, walked as
    /// the live stack is (`HeapSlot::from_mut_slice`'s twin). The borrow is
    /// exclusive, so no other access to the words can race the slots, in
    /// either build.
    #[inline(always)]
    pub fn from_mut_slice(values: &mut [TaggedValue]) -> &[ValueSlot] {
        // SAFETY: `TaggedValue` is `repr(transparent)` over `u64`, and
        // `ValueSlot` over `HeapSlot`, which is over `Cell<u64>` or, under
        // `threaded`, `AtomicU64` of `u64`'s size and alignment (asserted
        // in `patina-gc`); so the slice is a slice of slots of the same
        // length and layout. The exclusive borrow is handed on, shared, for
        // the same lifetime, so nothing else reaches the words meanwhile;
        // and each word is a value's, which `get` reads back.
        unsafe { &*(std::ptr::from_mut(values) as *const [ValueSlot]) }
    }

    /// The words of a heap object as a run of value slots, at their
    /// addresses: a VM continuation's payload (5d.6, #1056), while the VM
    /// makes it.
    ///
    /// # Safety
    ///
    /// Each slot holds a word a `TaggedValue` of the heap was written from,
    /// for as long as the run is lent.
    #[inline(always)]
    pub(crate) unsafe fn of_slots(slots: &[HeapSlot]) -> &[ValueSlot] {
        // SAFETY: `ValueSlot` is `repr(transparent)` over `HeapSlot`, so a
        // slice of one is a slice of the other, of the same length, layout
        // and lifetime; the caller promises that each word is a value's.
        unsafe { &*(std::ptr::from_ref(slots) as *const [ValueSlot]) }
    }

    /// The values a run of slots holds, as a slice of them: of slots
    /// nothing writes while it is lent.
    ///
    /// # Safety
    ///
    /// No slot of `run` is written, by any path, while the slice lives.
    #[inline(always)]
    pub(crate) unsafe fn frozen(run: &[ValueSlot]) -> &[TaggedValue] {
        // SAFETY: as `from_mut_slice`'s, the other way: the two types have
        // one size, alignment and layout, and each word is a value's. The
        // caller promises that nothing writes one meanwhile.
        unsafe { &*(std::ptr::from_ref(run) as *const [TaggedValue]) }
    }

    /// The run of slots `run` is, at the same addresses.
    #[inline(always)]
    fn slots(run: &[ValueSlot]) -> &[HeapSlot] {
        // SAFETY: `ValueSlot` is `repr(transparent)` over `HeapSlot`, so a
        // slice of one is a slice of the other, of the same length, layout
        // and lifetime.
        unsafe { &*(std::ptr::from_ref(run) as *const [HeapSlot]) }
    }
}

impl Clone for ValueSlot {
    #[inline(always)]
    fn clone(&self) -> Self {
        Self::new(self.get())
    }
}

impl std::fmt::Debug for ValueSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ValueSlot").field(&self.get()).finish()
    }
}

/// A value where it lives: the slot itself goes to the visitor, and a run
/// of slots in one report. The same body in both builds, with no copy.
impl Trace for ValueSlot {
    #[inline]
    fn trace<V: SlotVisitor + ?Sized>(&self, visitor: &mut V) {
        visitor.slot(&self.0);
    }

    #[inline]
    fn trace_slice<V: SlotVisitor + ?Sized>(slice: &[Self], visitor: &mut V) {
        visitor.slots(Self::slots(slice));
    }
}
