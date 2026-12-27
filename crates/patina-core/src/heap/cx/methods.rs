//! The `Heap` methods the safe crates call, on a context: generated from
//! their signatures once (#703), with `Value<'gc>` for every `TaggedValue`,
//! and kept by hand since. Each borrows the heap for its call, shared,
//! an allocation and a store as a read does (5e.2, #1057); a word the heap answers is
//! branded as it leaves ([`Cx::brand`]). Each is `#[inline]`, as most of the
//! accessors it wraps are: a call from another crate is not inlined without
//! it, and every read a safe crate made was a call (#704).
//!
//! The methods whose `Heap` form handed out a reference into the heap, or an
//! `Rc` payload a store could bypass the funnel through, are in the
//! [parent module](super), reshaped.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use num_bigint::BigInt;
use num_rational::BigRational;

use super::Cx;
use crate::error::SourceLocation;
use crate::heap::account::GcThreshold;
use crate::heap::handles::{Owned, OwnedEnvironment};
use crate::heap::telemetry::{HighWater, PauseWork};
use crate::heap::{HeapStats, SpineEnd};
use crate::numeric::NumericError;
use crate::value::Value;

impl<'gc> Cx<'gc> {
    /// [`Heap::alloc_bigint`](crate::Heap::alloc_bigint) on this context's heap.
    #[inline]
    pub fn alloc_bigint(&self, n: BigInt) -> Value<'gc> {
        let r = self.heap().alloc_bigint(n);
        self.brand(r)
    }

    /// [`Heap::alloc_bytevector`](crate::Heap::alloc_bytevector) on this context's heap.
    #[inline]
    pub fn alloc_bytevector(&self, bytes: Vec<u8>) -> Value<'gc> {
        self.alloc_bytevector_from(&bytes)
    }

    /// [`Self::alloc_bytevector`] of bytes a caller keeps, copied from the
    /// slice once (5d.3, #1056).
    #[inline]
    pub fn alloc_bytevector_from(&self, bytes: &[u8]) -> Value<'gc> {
        let r = self.heap().alloc_bytevector(bytes);
        self.brand(r)
    }

    /// [`Heap::alloc_bytevector_fill`](crate::Heap::alloc_bytevector_fill) on this context's heap.
    #[inline]
    pub fn alloc_bytevector_fill(&self, len: usize, fill: u8) -> Value<'gc> {
        let r = self.heap().alloc_bytevector_fill(len, fill);
        self.brand(r)
    }

    /// [`Heap::alloc_complex`](crate::Heap::alloc_complex) on this context's heap.
    #[inline]
    pub fn alloc_complex(&self, real: Value<'gc>, imag: Value<'gc>) -> Value<'gc> {
        let r = self.heap().alloc_complex(real.tagged(), imag.tagged());
        self.brand(r)
    }

    /// [`Heap::alloc_environment_specifier`](crate::Heap::alloc_environment_specifier) on this context's heap.
    #[inline]
    pub fn alloc_environment_specifier(
        &self,
        env: Rc<crate::environment::Environment>,
        mutable: bool,
    ) -> Value<'gc> {
        let r = self.heap().alloc_environment_specifier(env, mutable);
        self.brand(r)
    }

    /// [`Heap::alloc_ephemeron`](crate::Heap::alloc_ephemeron) on this context's heap.
    #[inline]
    pub fn alloc_ephemeron(&self, key: Value<'gc>, datum: Value<'gc>) -> Value<'gc> {
        let r = self.heap().alloc_ephemeron(key.tagged(), datum.tagged());
        self.brand(r)
    }

    /// [`Heap::alloc_identifier`](crate::Heap::alloc_identifier) on this context's heap.
    #[inline]
    pub fn alloc_identifier(&self, name: Rc<str>, scopes: crate::scope::ScopeSet) -> Value<'gc> {
        let r = self.heap().alloc_identifier(name, scopes);
        self.brand(r)
    }

    /// [`Heap::alloc_identifier_for`](crate::Heap::alloc_identifier_for) on this context's heap.
    /// Raw (`docs/README.md`, #790).
    #[inline]
    pub fn alloc_identifier_for(
        &self,
        symbol: Value<'gc>,
        scopes: crate::scope::ScopeSet,
    ) -> Value<'gc> {
        let r = self.heap().alloc_identifier_for(symbol.tagged(), scopes);
        self.brand(r)
    }

    /// [`Heap::alloc_label_placeholder`](crate::Heap::alloc_label_placeholder) on this context's heap.
    #[inline]
    pub fn alloc_label_placeholder(&self, label: usize) -> Value<'gc> {
        let r = self.heap().alloc_label_placeholder(label);
        self.brand(r)
    }

    /// [`Heap::label_placeholder`](crate::Heap::label_placeholder) on this context's heap.
    #[inline]
    pub fn label_placeholder(&self, tv: Value<'gc>) -> Option<usize> {
        self.heap().label_placeholder(tv.tagged())
    }

    /// [`Heap::alloc_macro`](crate::Heap::alloc_macro) on this context's heap.
    #[inline]
    pub fn alloc_macro(
        &self,
        body: Rc<crate::compiled_macro::CompiledMacro>,
        literals: Vec<Value<'gc>>,
    ) -> Value<'gc> {
        let r = self
            .heap()
            .alloc_macro(body, literals.into_iter().map(Value::tagged).collect());
        self.brand(r)
    }

    /// [`alloc_macro`](Self::alloc_macro) for a generated macro that
    /// carries `relinks` (#837), the relinked identifiers among `literals`,
    /// each with the record its generator's expansion relinked it to
    /// ([`Cx::linkable`] brands a form's pooled link for one). The object
    /// holds the records from here on, so they outlive the form's pool. A
    /// check build refuses a record no link may name, and a handle early
    /// binding branded. Raw: names `Carried`.
    #[inline]
    pub fn alloc_macro_with_relinks(
        &self,
        body: Rc<crate::compiled_macro::CompiledMacro>,
        literals: Vec<Value<'gc>>,
        relinks: Vec<crate::Carried<'gc>>,
    ) -> Value<'gc> {
        let r = self.heap().alloc_macro_with_relinks(
            body,
            literals.into_iter().map(Value::tagged).collect(),
            relinks
                .into_iter()
                .map(crate::Carried::into_stored)
                .collect(),
        );
        self.brand(r)
    }

    /// The relinked identifiers the macro object `mac` carries (#837), each
    /// record branded by this context, of `LinkKind::Relinked`: the macro
    /// is live in it, so the records it holds are. Empty, without
    /// allocating, for a macro that carries none and for a value that is no
    /// macro. Raw: names `Carried`.
    #[inline]
    pub fn macro_relinks(&self, mac: Value<'gc>) -> Vec<crate::Carried<'gc>> {
        let heap = self.heap();
        // `macro_relinks` answers a copy out of the payload (#1026): brand
        // it by value, one pass.
        heap.macro_relinks(mac.tagged())
            .into_iter()
            .map(crate::CarriedRelink::into_branded)
            .collect()
    }

    /// [`Heap::alloc_pair`](crate::Heap::alloc_pair) on this context's heap.
    #[inline]
    pub fn alloc_pair(&self, car: Value<'gc>, cdr: Value<'gc>) -> Value<'gc> {
        let r = self.heap().alloc_pair(car.tagged(), cdr.tagged());
        self.brand(r)
    }

    /// [`Heap::alloc_port`](crate::Heap::alloc_port) on this context's heap.
    #[inline]
    pub fn alloc_port(&self, port: Rc<crate::port::Port>) -> Value<'gc> {
        let r = self.heap().alloc_port(port);
        self.brand(r)
    }

    /// [`Heap::alloc_prompt_tag`](crate::Heap::alloc_prompt_tag) on this context's heap.
    #[inline]
    pub fn alloc_prompt_tag(&self, name: &str) -> Value<'gc> {
        let r = self.heap().alloc_prompt_tag(name);
        self.brand(r)
    }

    /// [`Heap::alloc_rational`](crate::Heap::alloc_rational) on this context's heap.
    #[inline]
    pub fn alloc_rational(&self, r: BigRational) -> Value<'gc> {
        let r = self.heap().alloc_rational(r);
        self.brand(r)
    }

    /// [`Heap::alloc_real`](crate::Heap::alloc_real) on this context's heap.
    #[inline]
    pub fn alloc_real(&self, f: f64) -> Value<'gc> {
        let r = self.heap().alloc_real(f);
        self.brand(r)
    }

    /// [`Heap::alloc_record_type`](crate::Heap::alloc_record_type) on this context's heap.
    #[inline]
    pub fn alloc_record_type(&self, name: &str, fields: &[&str]) -> Value<'gc> {
        let r = self.heap().alloc_record_type(name, fields);
        self.brand(r)
    }

    /// [`Heap::alloc_source_identifier`](crate::Heap::alloc_source_identifier) on this context's heap.
    #[inline]
    pub fn alloc_source_identifier(&self, name: Rc<str>) -> Value<'gc> {
        let r = self.heap().alloc_source_identifier(name);
        self.brand(r)
    }

    /// [`Heap::alloc_source_identifier_for`](crate::Heap::alloc_source_identifier_for) on this context's heap.
    /// Raw (`docs/README.md`, #790).
    #[inline]
    pub fn alloc_source_identifier_for(&self, symbol: Value<'gc>) -> Value<'gc> {
        let r = self.heap().alloc_source_identifier_for(symbol.tagged());
        self.brand(r)
    }

    /// [`Heap::alloc_string`](crate::Heap::alloc_string) on this context's heap.
    #[inline]
    pub fn alloc_string(&self, s: String) -> Value<'gc> {
        self.alloc_str(&s)
    }

    /// [`Self::alloc_string`] of text a caller keeps, copied from it once
    /// (5d.3, #1056).
    #[inline]
    pub fn alloc_str(&self, s: &str) -> Value<'gc> {
        let r = self.heap().alloc_str(s);
        self.brand(r)
    }

    /// [`Heap::alloc_string_chars`](crate::Heap::alloc_string_chars) on this context's heap.
    #[inline]
    pub fn alloc_string_chars(&self, chars: Vec<char>) -> Value<'gc> {
        self.alloc_string_chars_from(&chars)
    }

    /// [`Self::alloc_string_chars`] of characters a caller keeps, copied
    /// from the slice once (5d.3, #1056).
    #[inline]
    pub fn alloc_string_chars_from(&self, chars: &[char]) -> Value<'gc> {
        let r = self.heap().alloc_string_chars(chars);
        self.brand(r)
    }

    /// [`Heap::alloc_string_fill`](crate::Heap::alloc_string_fill) on this context's heap.
    #[inline]
    pub fn alloc_string_fill(&self, len: usize, fill: char) -> Value<'gc> {
        let r = self.heap().alloc_string_fill(len, fill);
        self.brand(r)
    }

    /// [`Heap::alloc_values`](crate::Heap::alloc_values) on this context's heap.
    #[inline]
    pub fn alloc_values(&self, values: Vec<Value<'gc>>) -> Value<'gc> {
        let r = self
            .heap()
            .alloc_values(values.into_iter().map(Value::tagged).collect());
        self.brand(r)
    }

    /// [`Heap::alloc_vector`](crate::Heap::alloc_vector) on this context's heap.
    #[inline]
    pub fn alloc_vector(&self, elements: Vec<Value<'gc>>) -> Value<'gc> {
        self.alloc_vector_from(&elements)
    }

    /// [`Self::alloc_vector`] of elements a caller keeps, copied from the
    /// slice once (5d.2, #1056).
    #[inline]
    pub fn alloc_vector_from(&self, elements: &[Value<'gc>]) -> Value<'gc> {
        let r = self.heap().alloc_vector(Value::tagged_slice(elements));
        self.brand(r)
    }

    /// [`Heap::alloc_vector_fill`](crate::Heap::alloc_vector_fill) on this context's heap.
    #[inline]
    pub fn alloc_vector_fill(&self, len: usize, fill: Value<'gc>) -> Value<'gc> {
        let r = self.heap().alloc_vector_fill(len, fill.tagged());
        self.brand(r)
    }

    /// [`Heap::angle`](crate::Heap::angle) on this context's heap.
    #[inline]
    pub fn angle(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().angle(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::binding_records`](crate::Heap::binding_records) on this context's heap.
    #[inline]
    pub fn binding_records(&self) -> usize {
        self.heap().binding_records()
    }

    /// [`Heap::bytes_since_gc`](crate::Heap::bytes_since_gc) on this context's heap.
    #[inline]
    pub fn bytes_since_gc(&self) -> usize {
        self.heap().bytes_since_gc()
    }

    /// [`Heap::bytevector_append`](crate::Heap::bytevector_append) on this context's heap.
    #[inline]
    pub fn bytevector_append(&self, sources: &[Value<'gc>]) -> Option<Value<'gc>> {
        let r = self.heap().bytevector_append(Value::tagged_slice(sources));
        r.map(|v| self.brand(v))
    }

    /// [`Heap::bytevector_copy`](crate::Heap::bytevector_copy) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn bytevector_copy(&self, source: Value<'gc>, range: Range<usize>) -> Option<Value<'gc>> {
        let r = self.heap().bytevector_copy(source.tagged(), range);
        r.map(|v| self.brand(v))
    }

    /// [`Heap::bytevector_copy_from`](crate::Heap::bytevector_copy_from) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn bytevector_copy_from(
        &self,
        to: Value<'gc>,
        at: usize,
        from: Value<'gc>,
        range: Range<usize>,
    ) -> bool {
        self.heap()
            .bytevector_copy_from(to.tagged(), at, from.tagged(), range)
    }

    /// [`Heap::bytevector_copy_into`](crate::Heap::bytevector_copy_into) on this context's heap.
    #[inline]
    pub fn bytevector_copy_into(&self, tv: Value<'gc>, at: usize, src: &[u8]) -> bool {
        self.heap().bytevector_copy_into(tv.tagged(), at, src)
    }

    /// [`Heap::bytevector_len`](crate::Heap::bytevector_len) on this context's heap.
    #[inline]
    pub fn bytevector_len(&self, tv: Value<'gc>) -> Option<usize> {
        self.heap().bytevector_len(tv.tagged())
    }

    /// [`Heap::bytevector_range`](crate::Heap::bytevector_range) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn bytevector_range(&self, tv: Value<'gc>, range: Range<usize>) -> Option<Vec<u8>> {
        self.heap().bytevector_range(tv.tagged(), range)
    }

    /// [`Heap::bytevector_u8_ref`](crate::Heap::bytevector_u8_ref) on this context's heap.
    #[inline]
    pub fn bytevector_u8_ref(&self, tv: Value<'gc>, index: usize) -> Option<u8> {
        self.heap().bytevector_u8_ref(tv.tagged(), index)
    }

    /// [`Heap::bytevector_u8_set`](crate::Heap::bytevector_u8_set) on this context's heap.
    #[inline]
    pub fn bytevector_u8_set(&self, tv: Value<'gc>, index: usize, byte: u8) -> bool {
        self.heap().bytevector_u8_set(tv.tagged(), index, byte)
    }

    /// [`Heap::car`](crate::Heap::car) on this context's heap.
    #[inline]
    pub fn car(&self, ptr: Value<'gc>) -> Value<'gc> {
        let r = self.heap().car(ptr.tagged());
        self.brand(r)
    }

    /// [`Heap::cells`](crate::Heap::cells) on this context's heap.
    #[inline]
    pub fn cells(&self) -> usize {
        self.heap().cells()
    }

    /// [`Heap::cdr`](crate::Heap::cdr) on this context's heap.
    #[inline]
    pub fn cdr(&self, ptr: Value<'gc>) -> Value<'gc> {
        let r = self.heap().cdr(ptr.tagged());
        self.brand(r)
    }

    /// [`Heap::code_units`](crate::Heap::code_units) on this context's heap.
    #[inline]
    pub fn code_units(&self) -> usize {
        self.heap().code_units()
    }

    /// [`Heap::heap_full`](crate::Heap::heap_full) on this context's heap.
    #[doc(hidden)]
    pub fn heap_full(&self) -> crate::HeapFull {
        self.heap().heap_full()
    }

    /// [`Heap::heap_limit`](crate::Heap::heap_limit) on this context's heap.
    #[inline]
    pub fn heap_limit(&self) -> usize {
        self.heap().heap_limit()
    }

    /// [`Heap::memory_budget`](crate::Heap::memory_budget) on this context's
    /// heap.
    #[inline]
    pub fn memory_budget(&self) -> Option<usize> {
        self.heap().memory_budget()
    }

    /// The stack's cap in bytes on this context's heap's machine
    /// ([`Carrier::stack_cap`](crate::Carrier::stack_cap), #907): 0 on the
    /// tree-walker, which keeps none. `(gc-stats)`'s `stack-limit`.
    #[inline]
    pub fn stack_cap(&self) -> usize {
        self.heap().mutator().stack_cap()
    }

    /// The bytes of its register stack this context's heap's machine holds
    /// committed ([`Carrier::stack_committed`](crate::Carrier::stack_committed),
    /// #909): 0 on the tree-walker, which keeps no such stack.
    /// `(gc-stats)`'s `committed-stack-bytes`.
    #[inline]
    pub fn stack_committed(&self) -> usize {
        self.heap().mutator().stack_committed()
    }

    /// [`Heap::core_syntax`](crate::Heap::core_syntax) on this context's heap.
    #[inline]
    pub fn core_syntax(&self, form: crate::core_syntax::CoreForm) -> Value<'gc> {
        let r = self.heap().core_syntax(form);
        self.brand(r)
    }

    /// [`Heap::interned_core_syntax`](crate::Heap::interned_core_syntax) on this context's heap.
    #[inline]
    pub fn interned_core_syntax(&self, form: crate::core_syntax::CoreForm) -> Option<Value<'gc>> {
        let r = self.heap().interned_core_syntax(form)?;
        Some(self.brand(r))
    }

    /// [`Heap::defer_collection`](crate::Heap::defer_collection) on this context's heap.
    #[inline]
    pub fn defer_collection(&self) {
        self.heap().defer_collection()
    }

    /// [`Heap::deferral_high_water`](crate::Heap::deferral_high_water) on this context's heap.
    #[inline]
    pub fn deferral_high_water(&self) -> HighWater {
        self.heap().deferral_high_water()
    }

    /// [`Heap::denominator`](crate::Heap::denominator) on this context's heap.
    #[inline]
    pub fn denominator(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().denominator(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::ephemeron_state`](crate::Heap::ephemeron_state) on this context's heap.
    #[inline]
    pub fn ephemeron_state(&self, tv: Value<'gc>) -> Option<Option<(Value<'gc>, Value<'gc>)>> {
        let r = self.heap().ephemeron_state(tv.tagged());
        r.map(|o| o.map(|(a, b)| (self.brand(a), self.brand(b))))
    }

    /// Whether the machine should run an idle collection before the wait the
    /// calling primitive is about to begin (5e.6, #1057; `heap/idle.rs`), if
    /// `waits` says that it is: asked last, and only where a collection could
    /// run, so never beneath a `NoGcScope`.
    ///
    /// Told yes, the primitive answers `EvalError::ContinuationEscape`, having
    /// changed nothing. The machine suspends its call, collects, and calls it
    /// again on the same arguments; asked again there, this says no, whatever
    /// the mode and whether or not the collection could run.
    ///
    /// Under `PATINA_DETERMINISTIC=1` this always says no: `waits` may depend
    /// on when a writer's bytes arrive.
    #[doc(hidden)]
    pub fn idle_first(&self, waits: impl FnOnce() -> bool) -> bool {
        self.heap()
            .idle_first(|| !crate::heap::idle::deterministic() && waits())
    }

    /// [`Cx::idle_first`] for a primitive whose call is the program's word
    /// that it is about to wait, `(notify-idle)`'s: it depends on nothing
    /// outside the program, so `PATINA_DETERMINISTIC=1` leaves it.
    #[doc(hidden)]
    pub fn idle_first_as_told(&self) -> bool {
        self.heap().idle_first(|| true)
    }

    /// Whether the heap's limit has room for the `bytes` bytes that the
    /// calling primitive is about to make, in the heap or outside it (5e.8,
    /// #1057; `heap/limit.rs`). Told [`Room::AfterCollection`], the primitive
    /// answers `EvalError::ContinuationEscape`, having changed nothing, as
    /// for [`Cx::idle_first`]; it is registered as one that asks
    /// (`PrimitiveFn::sized`). Told [`Room::None`], it answers
    /// `EvalError::heap_exhausted` (5e.9).
    ///
    /// [`Room::AfterCollection`]: crate::Room::AfterCollection
    /// [`Room::None`]: crate::Room::None
    #[doc(hidden)]
    #[inline]
    pub fn room_for(&self, bytes: usize) -> crate::Room {
        self.heap().room_for(bytes)
    }

    /// Whether [`Self::room_for`] could say no to `bytes`, for a primitive
    /// that has to look before it knows how many it needs.
    #[doc(hidden)]
    #[inline]
    pub fn may_lack_room(&self, bytes: usize) -> bool {
        self.heap().may_lack_room(bytes)
    }

    /// What the primitive that just answered `EvalError::ContinuationEscape`
    /// was told to have the machine do first, for the registry.
    #[doc(hidden)]
    pub fn asked_at_call(&self) -> crate::AtCall {
        self.heap().asked_at_call()
    }

    /// [`Heap::gc_threshold`](crate::Heap::gc_threshold) on this context's heap.
    #[inline]
    pub fn gc_threshold(&self) -> GcThreshold {
        self.heap().gc_threshold()
    }

    /// [`Heap::gcd_many`](crate::Heap::gcd_many) on this context's heap.
    #[inline]
    pub fn gcd_many(&self, args: &[Value<'gc>]) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().gcd_many(Value::tagged_slice(args));
        r.map(|w| self.brand(w))
    }

    /// [`Heap::get_bytevector_bytes`](crate::Heap::get_bytevector_bytes) on this context's heap.
    #[inline]
    pub fn get_bytevector_bytes(&self, tv: Value<'gc>) -> Option<Vec<u8>> {
        self.heap().get_bytevector_bytes(tv.tagged())
    }

    /// [`Heap::get_complex`](crate::Heap::get_complex) on this context's heap.
    #[inline]
    pub fn get_complex(&self, tv: Value<'gc>) -> Option<(Value<'gc>, Value<'gc>)> {
        let r = self.heap().get_complex(tv.tagged());
        r.map(|(a, b)| (self.brand(a), self.brand(b)))
    }

    /// [`Heap::get_core_syntax`](crate::Heap::get_core_syntax) on this context's heap.
    #[inline]
    pub fn get_core_syntax(&self, tv: Value<'gc>) -> Option<crate::core_syntax::CoreForm> {
        self.heap().get_core_syntax(tv.tagged())
    }

    /// [`Heap::get_identifier_data_any`](crate::Heap::get_identifier_data_any) on this context's heap.
    #[inline]
    pub fn get_identifier_data_any(
        &self,
        tv: Value<'gc>,
    ) -> Option<(Rc<str>, crate::scope::ScopeSet)> {
        self.heap().get_identifier_data_any(tv.tagged())
    }

    /// [`Heap::identifier_datum`](crate::Heap::identifier_datum) on this context's heap.
    /// Raw (`docs/README.md`, #790).
    #[inline]
    pub fn identifier_datum(&self, tv: Value<'gc>) -> Option<Value<'gc>> {
        let r = self.heap().identifier_datum(tv.tagged())?;
        Some(self.brand(r))
    }

    /// [`Heap::get_pair`](crate::Heap::get_pair) on this context's heap.
    #[inline]
    pub fn get_pair(&self, ptr: Value<'gc>) -> (Value<'gc>, Value<'gc>) {
        let r = self.heap().get_pair(ptr.tagged());
        (self.brand(r.0), self.brand(r.1))
    }

    /// [`Heap::get_procedure`](crate::Heap::get_procedure) on this context's heap:
    /// a primitive (a tree-walker closure is no `Procedure` since #990).
    #[inline]
    pub fn get_procedure(
        &self,
        tv: Value<'gc>,
    ) -> Option<std::rc::Rc<crate::procedure::Procedure>> {
        self.heap().get_procedure(tv.tagged())
    }

    /// [`Heap::get_real`](crate::Heap::get_real) on this context's heap.
    #[inline]
    pub fn get_real(&self, tv: Value<'gc>) -> Option<f64> {
        self.heap().get_real(tv.tagged())
    }

    /// [`Heap::get_string_contents`](crate::Heap::get_string_contents) on this context's heap.
    #[inline]
    pub fn get_string_contents(&self, tv: Value<'gc>) -> Option<String> {
        self.heap().get_string_contents(tv.tagged())
    }

    /// [`Heap::held`](crate::Heap::held) on this context's heap.
    #[inline]
    pub fn held(&self, handle: &Owned) -> Value<'gc> {
        let r = self.heap().held(handle);
        self.brand(r)
    }

    /// [`Heap::held_environment`](crate::Heap::held_environment) on this context's heap.
    #[inline]
    pub fn held_environment(
        &self,
        handle: &OwnedEnvironment,
    ) -> Rc<crate::environment::Environment> {
        self.heap().held_environment(handle)
    }

    /// [`Heap::hold`](crate::Heap::hold) on this context's heap.
    #[inline]
    pub fn hold(&self, value: Value<'gc>) -> Owned {
        self.heap().hold(value.tagged())
    }

    /// [`Heap::imag_part`](crate::Heap::imag_part) on this context's heap.
    #[inline]
    pub fn imag_part(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().imag_part(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::intern_symbol`](crate::Heap::intern_symbol) on this context's heap.
    #[inline]
    pub fn intern_symbol(&self, name: &str) -> Value<'gc> {
        let r = self.heap().intern_symbol(name);
        self.brand(r)
    }

    /// [`Heap::is_any_bytevector`](crate::Heap::is_any_bytevector) on this context's heap.
    #[inline]
    pub fn is_any_bytevector(&self, tv: Value<'gc>) -> bool {
        self.heap().is_any_bytevector(tv.tagged())
    }

    /// [`Heap::is_bigint`](crate::Heap::is_bigint) on this context's heap.
    #[inline]
    pub fn is_bigint(&self, tv: Value<'gc>) -> bool {
        self.heap().is_bigint(tv.tagged())
    }

    /// [`Heap::is_bytevector`](crate::Heap::is_bytevector) on this context's heap.
    #[inline]
    pub fn is_bytevector(&self, tv: Value<'gc>) -> bool {
        self.heap().is_bytevector(tv.tagged())
    }

    /// [`Heap::is_callable`](crate::Heap::is_callable) on this context's heap.
    #[inline]
    pub fn is_callable(&self, tv: Value<'gc>) -> bool {
        self.heap().is_callable(tv.tagged())
    }

    /// [`Heap::is_complex`](crate::Heap::is_complex) on this context's heap.
    #[inline]
    pub fn is_complex(&self, tv: Value<'gc>) -> bool {
        self.heap().is_complex(tv.tagged())
    }

    /// [`Heap::is_continuation`](crate::Heap::is_continuation) on this context's heap.
    #[inline]
    pub fn is_continuation(&self, tv: Value<'gc>) -> bool {
        self.heap().is_continuation(tv.tagged())
    }

    /// [`Heap::is_ephemeron`](crate::Heap::is_ephemeron) on this context's heap.
    #[inline]
    pub fn is_ephemeron(&self, tv: Value<'gc>) -> bool {
        self.heap().is_ephemeron(tv.tagged())
    }

    /// [`Heap::is_exact_number`](crate::Heap::is_exact_number) on this context's heap.
    #[inline]
    pub fn is_exact_number(&self, tv: Value<'gc>) -> bool {
        self.heap().is_exact_number(tv.tagged())
    }

    /// [`Heap::is_exact_zero`](crate::Heap::is_exact_zero) on this context's heap.
    #[inline]
    pub fn is_exact_zero(&self, tv: Value<'gc>) -> bool {
        self.heap().is_exact_zero(tv.tagged())
    }

    /// [`Heap::is_exception`](crate::Heap::is_exception) on this context's heap.
    #[inline]
    pub fn is_exception(&self, tv: Value<'gc>) -> bool {
        self.heap().is_exception(tv.tagged())
    }

    /// [`Heap::is_identifier`](crate::Heap::is_identifier) on this context's heap.
    #[inline]
    pub fn is_identifier(&self, tv: Value<'gc>) -> bool {
        self.heap().is_identifier(tv.tagged())
    }

    /// [`Heap::is_inexact_number`](crate::Heap::is_inexact_number) on this context's heap.
    #[inline]
    pub fn is_inexact_number(&self, tv: Value<'gc>) -> bool {
        self.heap().is_inexact_number(tv.tagged())
    }

    /// [`Heap::is_integer_r7rs`](crate::Heap::is_integer_r7rs) on this context's heap.
    #[inline]
    pub fn is_integer_r7rs(&self, tv: Value<'gc>) -> bool {
        self.heap().is_integer_r7rs(tv.tagged())
    }

    /// Whether `tv` is a library object: never. A library is no heap
    /// value: the variant that would have held one was never allocated, and
    /// #930 deleted it. Kept, answering `false`, so that code written
    /// against it keeps compiling; `library?` answers `#f` as it always did.
    #[inline]
    pub fn is_library(&self, tv: Value<'gc>) -> bool {
        let _ = tv;
        false
    }

    /// [`Heap::is_list`](crate::Heap::is_list) on this context's heap.
    #[inline]
    pub fn is_list(&self, tv: Value<'gc>) -> bool {
        self.heap().is_list(tv.tagged())
    }

    /// [`Heap::is_named`](crate::Heap::is_named) on this context's heap.
    #[inline]
    pub fn is_named(&self, tv: Value<'gc>, name: &str) -> bool {
        self.heap().is_named(tv.tagged(), name)
    }

    /// [`Heap::is_number`](crate::Heap::is_number) on this context's heap.
    #[inline]
    pub fn is_number(&self, tv: Value<'gc>) -> bool {
        self.heap().is_number(tv.tagged())
    }

    /// [`Heap::is_numeric_zero_tv`](crate::Heap::is_numeric_zero_tv) on this context's heap.
    #[inline]
    pub fn is_numeric_zero_tv(&self, tv: Value<'gc>) -> bool {
        self.heap().is_numeric_zero_tv(tv.tagged())
    }

    /// [`Heap::is_procedure`](crate::Heap::is_procedure) on this context's heap.
    #[inline]
    pub fn is_procedure(&self, tv: Value<'gc>) -> bool {
        self.heap().is_procedure(tv.tagged())
    }

    /// [`Heap::is_promise`](crate::Heap::is_promise) on this context's heap.
    #[inline]
    pub fn is_promise(&self, tv: Value<'gc>) -> bool {
        self.heap().is_promise(tv.tagged())
    }

    /// [`Heap::default_prompt_tag`](crate::Heap::default_prompt_tag) on this context's heap.
    #[inline]
    pub fn default_prompt_tag(&self) -> Value<'gc> {
        let r = self.heap().default_prompt_tag();
        self.brand(r)
    }

    /// [`Heap::prompt_tag_text`](crate::Heap::prompt_tag_text) on this context's heap.
    #[inline]
    pub fn prompt_tag_text(&self, tv: Value<'gc>) -> Option<String> {
        self.heap().prompt_tag_text(tv.tagged())
    }

    /// [`Heap::is_prompt_tag`](crate::Heap::is_prompt_tag) on this context's heap.
    #[inline]
    pub fn is_prompt_tag(&self, tv: Value<'gc>) -> bool {
        self.heap().is_prompt_tag(tv.tagged())
    }

    /// [`Heap::is_rational`](crate::Heap::is_rational) on this context's heap.
    #[inline]
    pub fn is_rational(&self, tv: Value<'gc>) -> bool {
        self.heap().is_rational(tv.tagged())
    }

    /// [`Heap::is_rational_r7rs`](crate::Heap::is_rational_r7rs) on this context's heap.
    #[inline]
    pub fn is_rational_r7rs(&self, tv: Value<'gc>) -> bool {
        self.heap().is_rational_r7rs(tv.tagged())
    }

    /// [`Heap::is_real`](crate::Heap::is_real) on this context's heap.
    #[inline]
    pub fn is_real(&self, tv: Value<'gc>) -> bool {
        self.heap().is_real(tv.tagged())
    }

    /// [`Heap::is_real_r7rs`](crate::Heap::is_real_r7rs) on this context's heap.
    #[inline]
    pub fn is_real_r7rs(&self, tv: Value<'gc>) -> bool {
        self.heap().is_real_r7rs(tv.tagged())
    }

    /// [`Heap::is_record`](crate::Heap::is_record) on this context's heap.
    #[inline]
    pub fn is_record(&self, tv: Value<'gc>) -> bool {
        self.heap().is_record(tv.tagged())
    }

    /// [`Heap::is_record_type`](crate::Heap::is_record_type) on this context's heap.
    #[inline]
    pub fn is_record_type(&self, tv: Value<'gc>) -> bool {
        self.heap().is_record_type(tv.tagged())
    }

    /// [`Heap::is_relinked_identifier`](crate::Heap::is_relinked_identifier) on this context's heap.
    #[inline]
    pub fn is_relinked_identifier(&self, value: Value<'gc>) -> bool {
        self.heap().is_relinked_identifier(value.tagged())
    }

    /// [`Heap::is_source_identifier`](crate::Heap::is_source_identifier) on this context's heap.
    #[inline]
    pub fn is_source_identifier(&self, value: Value<'gc>) -> bool {
        self.heap().is_source_identifier(value.tagged())
    }

    /// [`Heap::is_symbol`](crate::Heap::is_symbol) on this context's heap.
    #[inline]
    pub fn is_symbol(&self, tv: Value<'gc>) -> bool {
        self.heap().is_symbol(tv.tagged())
    }

    /// [`Heap::last_pause`](crate::Heap::last_pause) on this context's heap.
    #[inline]
    pub fn last_pause(&self) -> Duration {
        self.heap().last_pause()
    }

    /// [`Heap::last_work`](crate::Heap::last_work) on this context's heap.
    #[inline]
    pub fn last_work(&self) -> PauseWork {
        self.heap().last_work()
    }

    /// [`Heap::lcm_many`](crate::Heap::lcm_many) on this context's heap.
    #[inline]
    pub fn lcm_many(&self, args: &[Value<'gc>]) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().lcm_many(Value::tagged_slice(args));
        r.map(|w| self.brand(w))
    }

    /// [`Heap::list_append`](crate::Heap::list_append) on this context's heap.
    #[inline]
    pub fn list_append(&self, first: Value<'gc>, second: Value<'gc>) -> Option<Value<'gc>> {
        let r = self.heap().list_append(first.tagged(), second.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::list_len`](crate::Heap::list_len) on this context's heap.
    #[inline]
    pub fn list_len(&self, tv: Value<'gc>) -> Option<usize> {
        self.heap().list_len(tv.tagged())
    }

    /// [`Heap::list_ref`](crate::Heap::list_ref) on this context's heap.
    #[inline]
    pub fn list_ref(&self, tv: Value<'gc>, index: usize) -> Option<Value<'gc>> {
        let r = self.heap().list_ref(tv.tagged(), index);
        r.map(|w| self.brand(w))
    }

    /// [`Heap::list_reverse`](crate::Heap::list_reverse) on this context's heap.
    #[inline]
    pub fn list_reverse(&self, tv: Value<'gc>) -> Option<Value<'gc>> {
        let r = self.heap().list_reverse(tv.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::list_tail`](crate::Heap::list_tail) on this context's heap.
    #[inline]
    pub fn list_tail(&self, tv: Value<'gc>, n: usize) -> Option<Value<'gc>> {
        let r = self.heap().list_tail(tv.tagged(), n);
        r.map(|w| self.brand(w))
    }

    /// [`Heap::list_to_vec`](crate::Heap::list_to_vec) on this context's heap.
    #[inline]
    pub fn list_to_vec(&self, tv: Value<'gc>) -> Option<Vec<Value<'gc>>> {
        let r = self.heap().list_to_vec(tv.tagged());
        r.map(|v| self.brand_vec(v))
    }

    /// [`Heap::magnitude`](crate::Heap::magnitude) on this context's heap.
    #[inline]
    pub fn magnitude(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().magnitude(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::make_polar`](crate::Heap::make_polar) on this context's heap.
    #[inline]
    pub fn make_polar(
        &self,
        magnitude: Value<'gc>,
        angle: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().make_polar(magnitude.tagged(), angle.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::make_rectangular`](crate::Heap::make_rectangular) on this context's heap.
    #[inline]
    pub fn make_rectangular(
        &self,
        real: Value<'gc>,
        imag: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().make_rectangular(real.tagged(), imag.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::mmu`](crate::Heap::mmu) on this context's heap.
    #[inline]
    pub fn mmu(&self, ms: u64) -> Option<f64> {
        self.heap().mmu(ms)
    }

    /// [`Heap::namespaces`](crate::Heap::namespaces) on this context's heap.
    #[inline]
    pub fn namespaces(&self) -> usize {
        self.heap().namespaces()
    }

    /// [`Heap::numerator`](crate::Heap::numerator) on this context's heap.
    #[inline]
    pub fn numerator(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numerator(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_abs`](crate::Heap::numeric_abs) on this context's heap.
    #[inline]
    pub fn numeric_abs(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_abs(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_acos`](crate::Heap::numeric_acos) on this context's heap.
    #[inline]
    pub fn numeric_acos(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_acos(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_add`](crate::Heap::numeric_add) on this context's heap.
    #[inline]
    pub fn numeric_add(&self, a: Value<'gc>, b: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_add(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_asin`](crate::Heap::numeric_asin) on this context's heap.
    #[inline]
    pub fn numeric_asin(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_asin(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_atan`](crate::Heap::numeric_atan) on this context's heap.
    #[inline]
    pub fn numeric_atan(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_atan(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_atan2`](crate::Heap::numeric_atan2) on this context's heap.
    #[inline]
    pub fn numeric_atan2(&self, y: Value<'gc>, x: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_atan2(y.tagged(), x.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_ceiling`](crate::Heap::numeric_ceiling) on this context's heap.
    #[inline]
    pub fn numeric_ceiling(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_ceiling(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_cos`](crate::Heap::numeric_cos) on this context's heap.
    #[inline]
    pub fn numeric_cos(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_cos(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_div`](crate::Heap::numeric_div) on this context's heap.
    #[inline]
    pub fn numeric_div(&self, a: Value<'gc>, b: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_div(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_eq_cmp`](crate::Heap::numeric_eq_cmp) on this context's heap.
    #[inline]
    pub fn numeric_eq_cmp(&self, a: Value<'gc>, b: Value<'gc>) -> Result<bool, NumericError> {
        self.heap().numeric_eq_cmp(a.tagged(), b.tagged())
    }

    /// [`Heap::numeric_exp`](crate::Heap::numeric_exp) on this context's heap.
    #[inline]
    pub fn numeric_exp(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_exp(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_expt`](crate::Heap::numeric_expt) on this context's heap.
    #[inline]
    pub fn numeric_expt(
        &self,
        base: Value<'gc>,
        power: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_expt(base.tagged(), power.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_floor`](crate::Heap::numeric_floor) on this context's heap.
    #[inline]
    pub fn numeric_floor(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_floor(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_floor_quotient`](crate::Heap::numeric_floor_quotient) on this context's heap.
    #[inline]
    pub fn numeric_floor_quotient(
        &self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_floor_quotient(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_floor_remainder`](crate::Heap::numeric_floor_remainder) on this context's heap.
    #[inline]
    pub fn numeric_floor_remainder(
        &self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_floor_remainder(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_ge`](crate::Heap::numeric_ge) on this context's heap.
    #[inline]
    pub fn numeric_ge(&self, a: Value<'gc>, b: Value<'gc>) -> Result<bool, NumericError> {
        self.heap().numeric_ge(a.tagged(), b.tagged())
    }

    /// [`Heap::numeric_gt`](crate::Heap::numeric_gt) on this context's heap.
    #[inline]
    pub fn numeric_gt(&self, a: Value<'gc>, b: Value<'gc>) -> Result<bool, NumericError> {
        self.heap().numeric_gt(a.tagged(), b.tagged())
    }

    /// [`Heap::numeric_is_finite`](crate::Heap::numeric_is_finite) on this context's heap.
    #[inline]
    pub fn numeric_is_finite(&self, tv: Value<'gc>) -> Option<bool> {
        self.heap().numeric_is_finite(tv.tagged())
    }

    /// [`Heap::numeric_is_infinite`](crate::Heap::numeric_is_infinite) on this context's heap.
    #[inline]
    pub fn numeric_is_infinite(&self, tv: Value<'gc>) -> Option<bool> {
        self.heap().numeric_is_infinite(tv.tagged())
    }

    /// [`Heap::numeric_is_nan`](crate::Heap::numeric_is_nan) on this context's heap.
    #[inline]
    pub fn numeric_is_nan(&self, tv: Value<'gc>) -> Option<bool> {
        self.heap().numeric_is_nan(tv.tagged())
    }

    /// [`Heap::numeric_le`](crate::Heap::numeric_le) on this context's heap.
    #[inline]
    pub fn numeric_le(&self, a: Value<'gc>, b: Value<'gc>) -> Result<bool, NumericError> {
        self.heap().numeric_le(a.tagged(), b.tagged())
    }

    /// [`Heap::numeric_log`](crate::Heap::numeric_log) on this context's heap.
    #[inline]
    pub fn numeric_log(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_log(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_log_base`](crate::Heap::numeric_log_base) on this context's heap.
    #[inline]
    pub fn numeric_log_base(
        &self,
        x: Value<'gc>,
        base: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_log_base(x.tagged(), base.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_lt`](crate::Heap::numeric_lt) on this context's heap.
    #[inline]
    pub fn numeric_lt(&self, a: Value<'gc>, b: Value<'gc>) -> Result<bool, NumericError> {
        self.heap().numeric_lt(a.tagged(), b.tagged())
    }

    /// [`Heap::numeric_max`](crate::Heap::numeric_max) on this context's heap.
    #[inline]
    pub fn numeric_max(&self, a: Value<'gc>, b: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_max(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_min`](crate::Heap::numeric_min) on this context's heap.
    #[inline]
    pub fn numeric_min(&self, a: Value<'gc>, b: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_min(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_modulo`](crate::Heap::numeric_modulo) on this context's heap.
    #[inline]
    pub fn numeric_modulo(&self, a: Value<'gc>, b: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_modulo(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_mul`](crate::Heap::numeric_mul) on this context's heap.
    #[inline]
    pub fn numeric_mul(&self, a: Value<'gc>, b: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_mul(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_neg`](crate::Heap::numeric_neg) on this context's heap.
    #[inline]
    pub fn numeric_neg(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_neg(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_quotient`](crate::Heap::numeric_quotient) on this context's heap.
    #[inline]
    pub fn numeric_quotient(
        &self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_quotient(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_remainder`](crate::Heap::numeric_remainder) on this context's heap.
    #[inline]
    pub fn numeric_remainder(
        &self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_remainder(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_round`](crate::Heap::numeric_round) on this context's heap.
    #[inline]
    pub fn numeric_round(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_round(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_sin`](crate::Heap::numeric_sin) on this context's heap.
    #[inline]
    pub fn numeric_sin(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_sin(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_sqrt`](crate::Heap::numeric_sqrt) on this context's heap.
    #[inline]
    pub fn numeric_sqrt(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_sqrt(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_square`](crate::Heap::numeric_square) on this context's heap.
    #[inline]
    pub fn numeric_square(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_square(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_sub`](crate::Heap::numeric_sub) on this context's heap.
    #[inline]
    pub fn numeric_sub(&self, a: Value<'gc>, b: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_sub(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_tan`](crate::Heap::numeric_tan) on this context's heap.
    #[inline]
    pub fn numeric_tan(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_tan(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_to_f64`](crate::Heap::numeric_to_f64) on this context's heap.
    #[inline]
    pub fn numeric_to_f64(&self, tv: Value<'gc>) -> Result<f64, NumericError> {
        self.heap().numeric_to_f64(tv.tagged())
    }

    /// [`Heap::numeric_truncate`](crate::Heap::numeric_truncate) on this context's heap.
    #[inline]
    pub fn numeric_truncate(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().numeric_truncate(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::open_file_ports`](crate::Heap::open_file_ports) on this context's heap.
    #[inline]
    pub fn open_file_ports(&self) -> usize {
        self.heap().open_file_ports()
    }

    /// [`Heap::port_entries`](crate::Heap::port_entries) on this context's heap.
    #[inline]
    pub fn port_entries(&self) -> usize {
        self.heap().port_entries()
    }

    /// [`Heap::pause_max`](crate::Heap::pause_max) on this context's heap.
    #[inline]
    pub fn pause_max(&self) -> Duration {
        self.heap().pause_max()
    }

    /// [`Heap::pause_total`](crate::Heap::pause_total) on this context's heap.
    #[inline]
    pub fn pause_total(&self) -> Duration {
        self.heap().pause_total()
    }

    /// [`Heap::promise_update`](crate::Heap::promise_update) on this context's heap.
    #[inline]
    pub fn promise_update(&self, outer: Value<'gc>, inner: Value<'gc>) {
        self.heap().promise_update(outer.tagged(), inner.tagged())
    }

    /// [`Heap::real_part`](crate::Heap::real_part) on this context's heap.
    #[inline]
    pub fn real_part(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().real_part(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::record_source`](crate::Heap::record_source) on this context's heap.
    #[inline]
    pub fn record_source(&self, value: Value<'gc>, location: SourceLocation) {
        self.heap().record_source(value.tagged(), location)
    }

    /// [`Heap::scope_sets`](crate::Heap::scope_sets) on this context's heap.
    #[inline]
    pub fn scope_sets(&self) -> usize {
        self.heap().scope_sets()
    }

    /// [`Heap::set_held`](crate::Heap::set_held) on this context's heap.
    #[inline]
    pub fn set_held(&self, handle: &Owned, value: Value<'gc>) {
        self.heap().set_held(handle, value.tagged())
    }

    /// [`Heap::spine`](crate::Heap::spine) on this context's heap, with the
    /// tail of an improper list as a value.
    #[inline]
    pub fn spine(&self, tv: Value<'gc>) -> (Vec<Value<'gc>>, SpineEnd<Value<'gc>>) {
        let (elements, end) = self.heap().spine(tv.tagged());
        let end = match end {
            SpineEnd::Null => SpineEnd::Null,
            SpineEnd::Improper(tail) => SpineEnd::Improper(self.brand(tail)),
            SpineEnd::Circular => SpineEnd::Circular,
        };
        (self.brand_vec(elements), end)
    }

    /// [`Heap::spine_is_circular`](crate::Heap::spine_is_circular) on this context's heap.
    #[inline]
    pub fn spine_is_circular(&self, tv: Value<'gc>) -> bool {
        self.heap().spine_is_circular(tv.tagged())
    }

    /// [`Heap::stats`](crate::Heap::stats) on this context's heap.
    #[inline]
    pub fn stats(&self) -> HeapStats {
        self.heap().stats()
    }

    /// [`Heap::string_append`](crate::Heap::string_append) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn string_append(&self, sources: &[Value<'gc>]) -> Value<'gc> {
        let r = self.heap().string_append(Value::tagged_slice(sources));
        self.brand(r)
    }

    /// [`Heap::string_char`](crate::Heap::string_char) on this context's heap.
    #[inline]
    pub fn string_char(&self, ptr: Value<'gc>, index: usize) -> Option<char> {
        self.heap().string_char(ptr.tagged(), index)
    }

    /// [`Heap::string_copy`](crate::Heap::string_copy) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn string_copy(&self, source: Value<'gc>, range: Range<usize>) -> Value<'gc> {
        let r = self.heap().string_copy(source.tagged(), range);
        self.brand(r)
    }

    /// [`Heap::string_char_len`](crate::Heap::string_char_len) on this context's heap.
    #[inline]
    pub fn string_char_len(&self, ptr: Value<'gc>) -> usize {
        self.heap().string_char_len(ptr.tagged())
    }

    /// [`Heap::string_set_char`](crate::Heap::string_set_char) on this context's heap.
    #[inline]
    pub fn string_set_char(&self, ptr: Value<'gc>, index: usize, ch: char) {
        self.heap().string_set_char(ptr.tagged(), index, ch)
    }

    /// [`Heap::tagged_value_hash`](crate::Heap::tagged_value_hash) on this context's heap.
    #[inline]
    pub fn tagged_value_hash(&self, tv: Value<'gc>) -> u64 {
        self.heap().tagged_value_hash(tv.tagged())
    }

    /// [`Heap::tagged_value_hash_identity`](crate::Heap::tagged_value_hash_identity) on this context's heap.
    #[inline]
    pub fn tagged_value_hash_identity(&self, tv: Value<'gc>) -> u64 {
        self.heap().tagged_value_hash_identity(tv.tagged())
    }

    /// [`Heap::tagged_values_equal`](crate::Heap::tagged_values_equal) on this context's heap.
    #[inline]
    pub fn tagged_values_equal(&self, a: Value<'gc>, b: Value<'gc>) -> bool {
        self.heap().tagged_values_equal(a.tagged(), b.tagged())
    }

    /// [`Heap::to_exact`](crate::Heap::to_exact) on this context's heap.
    #[inline]
    pub fn to_exact(&self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap().to_exact(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::to_inexact`](crate::Heap::to_inexact) on this context's heap.
    #[inline]
    pub fn to_inexact(&self, a: Value<'gc>) -> Value<'gc> {
        let r = self.heap().to_inexact(a.tagged());
        self.brand(r)
    }

    /// [`Heap::try_pair`](crate::Heap::try_pair) on this context's heap.
    #[inline]
    pub fn try_pair(&self, tv: Value<'gc>) -> Option<(Value<'gc>, Value<'gc>)> {
        let r = self.heap().try_pair(tv.tagged());
        r.map(|(a, b)| (self.brand(a), self.brand(b)))
    }

    /// [`Heap::try_vector_len`](crate::Heap::try_vector_len) on this context's heap.
    #[inline]
    pub fn try_vector_len(&self, tv: Value<'gc>) -> Option<usize> {
        self.heap().try_vector_len(tv.tagged())
    }

    /// [`Heap::type_name`](crate::Heap::type_name) on this context's heap.
    #[inline]
    pub fn type_name(&self, tv: Value<'gc>) -> &'static str {
        self.heap().type_name(tv.tagged())
    }

    /// [`Heap::values_eq`](crate::Heap::values_eq) on this context's heap.
    #[inline]
    pub fn values_eq(&self, a: Value<'gc>, b: Value<'gc>) -> bool {
        self.heap().values_eq(a.tagged(), b.tagged())
    }

    /// [`Heap::values_eqv`](crate::Heap::values_eqv) on this context's heap.
    #[inline]
    pub fn values_eqv(&self, a: Value<'gc>, b: Value<'gc>) -> bool {
        self.heap().values_eqv(a.tagged(), b.tagged())
    }

    /// [`Heap::values_from`](crate::Heap::values_from) on this context's heap.
    #[inline]
    pub fn values_from(&self, values: Vec<Value<'gc>>) -> Value<'gc> {
        let r = self
            .heap()
            .values_from(values.into_iter().map(Value::tagged).collect());
        self.brand(r)
    }

    /// [`Heap::vector_copy`](crate::Heap::vector_copy) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn vector_copy(&self, source: Value<'gc>, range: Range<usize>) -> Value<'gc> {
        let r = self.heap().vector_copy(source.tagged(), range);
        self.brand(r)
    }

    /// [`Heap::vector_append`](crate::Heap::vector_append) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn vector_append(&self, sources: &[Value<'gc>]) -> Value<'gc> {
        let r = self.heap().vector_append(Value::tagged_slice(sources));
        self.brand(r)
    }

    /// [`Heap::vector_len`](crate::Heap::vector_len) on this context's heap.
    #[inline]
    pub fn vector_len(&self, ptr: Value<'gc>) -> usize {
        self.heap().vector_len(ptr.tagged())
    }

    /// [`Heap::vector_ref`](crate::Heap::vector_ref) on this context's heap.
    #[inline]
    pub fn vector_ref(&self, ptr: Value<'gc>, index: usize) -> Value<'gc> {
        let r = self.heap().vector_ref(ptr.tagged(), index);
        self.brand(r)
    }

    /// [`Heap::wait_high_water`](crate::Heap::wait_high_water) on this context's heap.
    #[inline]
    pub fn wait_high_water(&self) -> HighWater {
        self.heap().wait_high_water()
    }

    /// [`Heap::wait_time_max`](crate::Heap::wait_time_max) on this context's heap.
    #[inline]
    pub fn wait_time_max(&self) -> Duration {
        self.heap().wait_time_max()
    }
}
