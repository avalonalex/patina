//! The `Heap` methods the safe crates call, on a context: generated from
//! their signatures once (#703), with `Value<'gc>` for every `TaggedValue`,
//! and kept by hand since. A read borrows the heap for its call, an
//! allocation or a store borrows it mutably; a word the heap answers is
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
use crate::heap::telemetry::HighWater;
use crate::heap::{HeapStats, SpineEnd};
use crate::numeric::NumericError;
use crate::value::Value;

impl<'gc> Cx<'gc> {
    /// [`Heap::alloc_bigint`](crate::Heap::alloc_bigint) on this context's heap.
    #[inline]
    pub fn alloc_bigint(&mut self, n: BigInt) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_bigint(n);
        self.brand(r)
    }

    /// [`Heap::alloc_bytevector`](crate::Heap::alloc_bytevector) on this context's heap.
    #[inline]
    pub fn alloc_bytevector(&mut self, bytes: Vec<u8>) -> Value<'gc> {
        self.alloc_bytevector_from(&bytes)
    }

    /// [`Self::alloc_bytevector`] of bytes a caller keeps, copied from the
    /// slice once (5d.3, #1056).
    #[inline]
    pub fn alloc_bytevector_from(&mut self, bytes: &[u8]) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_bytevector(bytes);
        self.brand(r)
    }

    /// [`Heap::alloc_bytevector_fill`](crate::Heap::alloc_bytevector_fill) on this context's heap.
    #[inline]
    pub fn alloc_bytevector_fill(&mut self, len: usize, fill: u8) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_bytevector_fill(len, fill);
        self.brand(r)
    }

    /// [`Heap::alloc_complex`](crate::Heap::alloc_complex) on this context's heap.
    #[inline]
    pub fn alloc_complex(&mut self, real: Value<'gc>, imag: Value<'gc>) -> Value<'gc> {
        let r = self
            .heap
            .borrow_mut()
            .alloc_complex(real.tagged(), imag.tagged());
        self.brand(r)
    }

    /// [`Heap::alloc_environment_specifier`](crate::Heap::alloc_environment_specifier) on this context's heap.
    #[inline]
    pub fn alloc_environment_specifier(
        &mut self,
        env: Rc<crate::environment::Environment>,
        mutable: bool,
    ) -> Value<'gc> {
        let r = self
            .heap
            .borrow_mut()
            .alloc_environment_specifier(env, mutable);
        self.brand(r)
    }

    /// [`Heap::alloc_ephemeron`](crate::Heap::alloc_ephemeron) on this context's heap.
    #[inline]
    pub fn alloc_ephemeron(&mut self, key: Value<'gc>, datum: Value<'gc>) -> Value<'gc> {
        let r = self
            .heap
            .borrow_mut()
            .alloc_ephemeron(key.tagged(), datum.tagged());
        self.brand(r)
    }

    /// [`Heap::alloc_identifier`](crate::Heap::alloc_identifier) on this context's heap.
    #[inline]
    pub fn alloc_identifier(
        &mut self,
        name: Rc<str>,
        scopes: crate::scope::ScopeSet,
    ) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_identifier(name, scopes);
        self.brand(r)
    }

    /// [`Heap::alloc_identifier_for`](crate::Heap::alloc_identifier_for) on this context's heap.
    /// Raw (`docs/README.md`, #790).
    #[inline]
    pub fn alloc_identifier_for(
        &mut self,
        symbol: Value<'gc>,
        scopes: crate::scope::ScopeSet,
    ) -> Value<'gc> {
        let r = self
            .heap
            .borrow_mut()
            .alloc_identifier_for(symbol.tagged(), scopes);
        self.brand(r)
    }

    /// [`Heap::alloc_label_placeholder`](crate::Heap::alloc_label_placeholder) on this context's heap.
    #[inline]
    pub fn alloc_label_placeholder(&mut self, label: usize) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_label_placeholder(label);
        self.brand(r)
    }

    /// [`Heap::label_placeholder`](crate::Heap::label_placeholder) on this context's heap.
    #[inline]
    pub fn label_placeholder(&self, tv: Value<'gc>) -> Option<usize> {
        self.heap.borrow().label_placeholder(tv.tagged())
    }

    /// [`Heap::alloc_macro`](crate::Heap::alloc_macro) on this context's heap.
    #[inline]
    pub fn alloc_macro(
        &mut self,
        body: Rc<crate::compiled_macro::CompiledMacro>,
        literals: Vec<Value<'gc>>,
    ) -> Value<'gc> {
        let r = self
            .heap
            .borrow_mut()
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
        &mut self,
        body: Rc<crate::compiled_macro::CompiledMacro>,
        literals: Vec<Value<'gc>>,
        relinks: Vec<crate::Carried<'gc>>,
    ) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_macro_with_relinks(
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
        let heap = self.heap.borrow();
        // `macro_relinks` answers a copy out of the payload (#1026): brand
        // it by value, one pass.
        heap.macro_relinks(mac.tagged())
            .into_iter()
            .map(crate::CarriedRelink::into_branded)
            .collect()
    }

    /// [`Heap::alloc_pair`](crate::Heap::alloc_pair) on this context's heap.
    #[inline]
    pub fn alloc_pair(&mut self, car: Value<'gc>, cdr: Value<'gc>) -> Value<'gc> {
        let r = self
            .heap
            .borrow_mut()
            .alloc_pair(car.tagged(), cdr.tagged());
        self.brand(r)
    }

    /// [`Heap::alloc_port`](crate::Heap::alloc_port) on this context's heap.
    #[inline]
    pub fn alloc_port(&mut self, port: Rc<crate::port::Port>) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_port(port);
        self.brand(r)
    }

    /// [`Heap::alloc_prompt_tag`](crate::Heap::alloc_prompt_tag) on this context's heap.
    #[inline]
    pub fn alloc_prompt_tag(&mut self, name: &str) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_prompt_tag(name);
        self.brand(r)
    }

    /// [`Heap::alloc_rational`](crate::Heap::alloc_rational) on this context's heap.
    #[inline]
    pub fn alloc_rational(&mut self, r: BigRational) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_rational(r);
        self.brand(r)
    }

    /// [`Heap::alloc_real`](crate::Heap::alloc_real) on this context's heap.
    #[inline]
    pub fn alloc_real(&mut self, f: f64) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_real(f);
        self.brand(r)
    }

    /// [`Heap::alloc_record_type`](crate::Heap::alloc_record_type) on this context's heap.
    #[inline]
    pub fn alloc_record_type(&mut self, name: &str, fields: &[&str]) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_record_type(name, fields);
        self.brand(r)
    }

    /// [`Heap::alloc_source_identifier`](crate::Heap::alloc_source_identifier) on this context's heap.
    #[inline]
    pub fn alloc_source_identifier(&mut self, name: Rc<str>) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_source_identifier(name);
        self.brand(r)
    }

    /// [`Heap::alloc_source_identifier_for`](crate::Heap::alloc_source_identifier_for) on this context's heap.
    /// Raw (`docs/README.md`, #790).
    #[inline]
    pub fn alloc_source_identifier_for(&mut self, symbol: Value<'gc>) -> Value<'gc> {
        let r = self
            .heap
            .borrow_mut()
            .alloc_source_identifier_for(symbol.tagged());
        self.brand(r)
    }

    /// [`Heap::alloc_string`](crate::Heap::alloc_string) on this context's heap.
    #[inline]
    pub fn alloc_string(&mut self, s: String) -> Value<'gc> {
        self.alloc_str(&s)
    }

    /// [`Self::alloc_string`] of text a caller keeps, copied from it once
    /// (5d.3, #1056).
    #[inline]
    pub fn alloc_str(&mut self, s: &str) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_str(s);
        self.brand(r)
    }

    /// [`Heap::alloc_string_chars`](crate::Heap::alloc_string_chars) on this context's heap.
    #[inline]
    pub fn alloc_string_chars(&mut self, chars: Vec<char>) -> Value<'gc> {
        self.alloc_string_chars_from(&chars)
    }

    /// [`Self::alloc_string_chars`] of characters a caller keeps, copied
    /// from the slice once (5d.3, #1056).
    #[inline]
    pub fn alloc_string_chars_from(&mut self, chars: &[char]) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_string_chars(chars);
        self.brand(r)
    }

    /// [`Heap::alloc_string_fill`](crate::Heap::alloc_string_fill) on this context's heap.
    #[inline]
    pub fn alloc_string_fill(&mut self, len: usize, fill: char) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_string_fill(len, fill);
        self.brand(r)
    }

    /// [`Heap::alloc_values`](crate::Heap::alloc_values) on this context's heap.
    #[inline]
    pub fn alloc_values(&mut self, values: Vec<Value<'gc>>) -> Value<'gc> {
        let r = self
            .heap
            .borrow_mut()
            .alloc_values(values.into_iter().map(Value::tagged).collect());
        self.brand(r)
    }

    /// [`Heap::alloc_vector`](crate::Heap::alloc_vector) on this context's heap.
    #[inline]
    pub fn alloc_vector(&mut self, elements: Vec<Value<'gc>>) -> Value<'gc> {
        self.alloc_vector_from(&elements)
    }

    /// [`Self::alloc_vector`] of elements a caller keeps, copied from the
    /// slice once (5d.2, #1056).
    #[inline]
    pub fn alloc_vector_from(&mut self, elements: &[Value<'gc>]) -> Value<'gc> {
        let r = self
            .heap
            .borrow_mut()
            .alloc_vector(Value::tagged_slice(elements));
        self.brand(r)
    }

    /// [`Heap::alloc_vector_fill`](crate::Heap::alloc_vector_fill) on this context's heap.
    #[inline]
    pub fn alloc_vector_fill(&mut self, len: usize, fill: Value<'gc>) -> Value<'gc> {
        let r = self.heap.borrow_mut().alloc_vector_fill(len, fill.tagged());
        self.brand(r)
    }

    /// [`Heap::angle`](crate::Heap::angle) on this context's heap.
    #[inline]
    pub fn angle(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().angle(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::binding_records`](crate::Heap::binding_records) on this context's heap.
    #[inline]
    pub fn binding_records(&self) -> usize {
        self.heap.borrow().binding_records()
    }

    /// [`Heap::bytes_since_gc`](crate::Heap::bytes_since_gc) on this context's heap.
    #[inline]
    pub fn bytes_since_gc(&self) -> usize {
        self.heap.borrow().bytes_since_gc()
    }

    /// [`Heap::bytevector_append`](crate::Heap::bytevector_append) on this context's heap.
    #[inline]
    pub fn bytevector_append(&mut self, sources: &[Value<'gc>]) -> Option<Value<'gc>> {
        let r = (self.heap.borrow_mut()).bytevector_append(Value::tagged_slice(sources));
        r.map(|v| self.brand(v))
    }

    /// [`Heap::bytevector_copy`](crate::Heap::bytevector_copy) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn bytevector_copy(
        &mut self,
        source: Value<'gc>,
        range: Range<usize>,
    ) -> Option<Value<'gc>> {
        let r = (self.heap.borrow_mut()).bytevector_copy(source.tagged(), range);
        r.map(|v| self.brand(v))
    }

    /// [`Heap::bytevector_copy_from`](crate::Heap::bytevector_copy_from) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn bytevector_copy_from(
        &mut self,
        to: Value<'gc>,
        at: usize,
        from: Value<'gc>,
        range: Range<usize>,
    ) -> bool {
        (self.heap.borrow_mut()).bytevector_copy_from(to.tagged(), at, from.tagged(), range)
    }

    /// [`Heap::bytevector_copy_into`](crate::Heap::bytevector_copy_into) on this context's heap.
    #[inline]
    pub fn bytevector_copy_into(&mut self, tv: Value<'gc>, at: usize, src: &[u8]) -> bool {
        self.heap
            .borrow_mut()
            .bytevector_copy_into(tv.tagged(), at, src)
    }

    /// [`Heap::bytevector_len`](crate::Heap::bytevector_len) on this context's heap.
    #[inline]
    pub fn bytevector_len(&self, tv: Value<'gc>) -> Option<usize> {
        self.heap.borrow().bytevector_len(tv.tagged())
    }

    /// [`Heap::bytevector_range`](crate::Heap::bytevector_range) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn bytevector_range(&self, tv: Value<'gc>, range: Range<usize>) -> Option<Vec<u8>> {
        self.heap.borrow().bytevector_range(tv.tagged(), range)
    }

    /// [`Heap::bytevector_u8_ref`](crate::Heap::bytevector_u8_ref) on this context's heap.
    #[inline]
    pub fn bytevector_u8_ref(&self, tv: Value<'gc>, index: usize) -> Option<u8> {
        self.heap.borrow().bytevector_u8_ref(tv.tagged(), index)
    }

    /// [`Heap::bytevector_u8_set`](crate::Heap::bytevector_u8_set) on this context's heap.
    #[inline]
    pub fn bytevector_u8_set(&mut self, tv: Value<'gc>, index: usize, byte: u8) -> bool {
        self.heap
            .borrow_mut()
            .bytevector_u8_set(tv.tagged(), index, byte)
    }

    /// [`Heap::car`](crate::Heap::car) on this context's heap.
    #[inline]
    pub fn car(&self, ptr: Value<'gc>) -> Value<'gc> {
        let r = self.heap.borrow().car(ptr.tagged());
        self.brand(r)
    }

    /// [`Heap::cells`](crate::Heap::cells) on this context's heap.
    #[inline]
    pub fn cells(&self) -> usize {
        self.heap.borrow().cells()
    }

    /// [`Heap::cdr`](crate::Heap::cdr) on this context's heap.
    #[inline]
    pub fn cdr(&self, ptr: Value<'gc>) -> Value<'gc> {
        let r = self.heap.borrow().cdr(ptr.tagged());
        self.brand(r)
    }

    /// [`Heap::code_units`](crate::Heap::code_units) on this context's heap.
    #[inline]
    pub fn code_units(&self) -> usize {
        self.heap.borrow().code_units()
    }

    /// The stack's cap in bytes on this context's heap's machine
    /// ([`Carrier::stack_cap`](crate::Carrier::stack_cap), #907): 0 on the
    /// tree-walker, which keeps none. `(gc-stats)`'s `stack-limit`.
    #[inline]
    pub fn stack_cap(&self) -> usize {
        self.heap.borrow().mutator().stack_cap()
    }

    /// The bytes of its register stack this context's heap's machine holds
    /// committed ([`Carrier::stack_committed`](crate::Carrier::stack_committed),
    /// #909): 0 on the tree-walker, which keeps no such stack.
    /// `(gc-stats)`'s `committed-stack-bytes`.
    #[inline]
    pub fn stack_committed(&self) -> usize {
        self.heap.borrow().mutator().stack_committed()
    }

    /// [`Heap::core_syntax`](crate::Heap::core_syntax) on this context's heap.
    #[inline]
    pub fn core_syntax(&mut self, form: crate::core_syntax::CoreForm) -> Value<'gc> {
        let r = self.heap.borrow_mut().core_syntax(form);
        self.brand(r)
    }

    /// [`Heap::interned_core_syntax`](crate::Heap::interned_core_syntax) on this context's heap.
    #[inline]
    pub fn interned_core_syntax(&self, form: crate::core_syntax::CoreForm) -> Option<Value<'gc>> {
        let r = self.heap.borrow().interned_core_syntax(form)?;
        Some(self.brand(r))
    }

    /// [`Heap::defer_collection`](crate::Heap::defer_collection) on this context's heap.
    #[inline]
    pub fn defer_collection(&mut self) {
        self.heap.borrow_mut().defer_collection()
    }

    /// [`Heap::deferral_high_water`](crate::Heap::deferral_high_water) on this context's heap.
    #[inline]
    pub fn deferral_high_water(&self) -> HighWater {
        self.heap.borrow().deferral_high_water()
    }

    /// [`Heap::denominator`](crate::Heap::denominator) on this context's heap.
    #[inline]
    pub fn denominator(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().denominator(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::ephemeron_state`](crate::Heap::ephemeron_state) on this context's heap.
    #[inline]
    pub fn ephemeron_state(&self, tv: Value<'gc>) -> Option<Option<(Value<'gc>, Value<'gc>)>> {
        let r = self.heap.borrow().ephemeron_state(tv.tagged());
        r.map(|o| o.map(|(a, b)| (self.brand(a), self.brand(b))))
    }

    /// [`Heap::gc_threshold`](crate::Heap::gc_threshold) on this context's heap.
    #[inline]
    pub fn gc_threshold(&self) -> GcThreshold {
        self.heap.borrow().gc_threshold()
    }

    /// [`Heap::gcd_many`](crate::Heap::gcd_many) on this context's heap.
    #[inline]
    pub fn gcd_many(&mut self, args: &[Value<'gc>]) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().gcd_many(Value::tagged_slice(args));
        r.map(|w| self.brand(w))
    }

    /// [`Heap::get_bytevector_bytes`](crate::Heap::get_bytevector_bytes) on this context's heap.
    #[inline]
    pub fn get_bytevector_bytes(&self, tv: Value<'gc>) -> Option<Vec<u8>> {
        self.heap.borrow().get_bytevector_bytes(tv.tagged())
    }

    /// [`Heap::get_complex`](crate::Heap::get_complex) on this context's heap.
    #[inline]
    pub fn get_complex(&self, tv: Value<'gc>) -> Option<(Value<'gc>, Value<'gc>)> {
        let r = self.heap.borrow().get_complex(tv.tagged());
        r.map(|(a, b)| (self.brand(a), self.brand(b)))
    }

    /// [`Heap::get_core_syntax`](crate::Heap::get_core_syntax) on this context's heap.
    #[inline]
    pub fn get_core_syntax(&self, tv: Value<'gc>) -> Option<crate::core_syntax::CoreForm> {
        self.heap.borrow().get_core_syntax(tv.tagged())
    }

    /// [`Heap::get_identifier_data_any`](crate::Heap::get_identifier_data_any) on this context's heap.
    #[inline]
    pub fn get_identifier_data_any(
        &self,
        tv: Value<'gc>,
    ) -> Option<(Rc<str>, crate::scope::ScopeSet)> {
        self.heap.borrow().get_identifier_data_any(tv.tagged())
    }

    /// [`Heap::identifier_datum`](crate::Heap::identifier_datum) on this context's heap.
    /// Raw (`docs/README.md`, #790).
    #[inline]
    pub fn identifier_datum(&mut self, tv: Value<'gc>) -> Option<Value<'gc>> {
        let r = self.heap.borrow_mut().identifier_datum(tv.tagged())?;
        Some(self.brand(r))
    }

    /// [`Heap::get_pair`](crate::Heap::get_pair) on this context's heap.
    #[inline]
    pub fn get_pair(&self, ptr: Value<'gc>) -> (Value<'gc>, Value<'gc>) {
        let r = self.heap.borrow().get_pair(ptr.tagged());
        (self.brand(r.0), self.brand(r.1))
    }

    /// [`Heap::get_procedure`](crate::Heap::get_procedure) on this context's heap:
    /// a primitive (a tree-walker closure is no `Procedure` since #990).
    #[inline]
    pub fn get_procedure(
        &self,
        tv: Value<'gc>,
    ) -> Option<std::rc::Rc<crate::procedure::Procedure>> {
        self.heap.borrow().get_procedure(tv.tagged())
    }

    /// [`Heap::get_real`](crate::Heap::get_real) on this context's heap.
    #[inline]
    pub fn get_real(&self, tv: Value<'gc>) -> Option<f64> {
        self.heap.borrow().get_real(tv.tagged())
    }

    /// [`Heap::get_string_contents`](crate::Heap::get_string_contents) on this context's heap.
    #[inline]
    pub fn get_string_contents(&self, tv: Value<'gc>) -> Option<String> {
        self.heap.borrow().get_string_contents(tv.tagged())
    }

    /// [`Heap::held`](crate::Heap::held) on this context's heap.
    #[inline]
    pub fn held(&self, handle: &Owned) -> Value<'gc> {
        let r = self.heap.borrow().held(handle);
        self.brand(r)
    }

    /// [`Heap::held_environment`](crate::Heap::held_environment) on this context's heap.
    #[inline]
    pub fn held_environment(
        &self,
        handle: &OwnedEnvironment,
    ) -> Rc<crate::environment::Environment> {
        self.heap.borrow().held_environment(handle)
    }

    /// [`Heap::hold`](crate::Heap::hold) on this context's heap.
    #[inline]
    pub fn hold(&self, value: Value<'gc>) -> Owned {
        self.heap.borrow().hold(value.tagged())
    }

    /// [`Heap::hold_environment`](crate::Heap::hold_environment) on this context's heap.
    ///
    /// Deprecated with it (#831): it holds any environment of the heap, a
    /// frame included, on a type inside the embedding API's promise. The VM
    /// refuses to evaluate in a frame it holds, as `Heap::hold_environment`
    /// says (#835).
    #[deprecated(
        note = "use `Interpreter::new_environment`, which answers an environment held; this \
                holds any environment of the heap, a frame included, and goes at stage 5e (#831)"
    )]
    #[inline]
    #[allow(
        deprecated,
        reason = "the deprecated twin of a deprecated method, until 5e (#831)"
    )]
    pub fn hold_environment(&self, env: Rc<crate::environment::Environment>) -> OwnedEnvironment {
        self.heap.borrow().hold_environment(env)
    }

    /// [`Heap::imag_part`](crate::Heap::imag_part) on this context's heap.
    #[inline]
    pub fn imag_part(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().imag_part(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// Formerly [`Heap::inherit_source`](crate::Heap::inherit_source) on
    /// this context's heap. Does nothing (#793).
    #[deprecated(
        note = "a no-op since #793: every copy the heap makes of an identifier takes its \
                location (Cx::alloc_identifier_relocated and Cx::alloc_relinked_copy make \
                located copies), and a list is located by its head identifier"
    )]
    #[inline]
    pub fn inherit_source(&mut self, _original: Value<'gc>, _copy: Value<'gc>) {}

    /// [`Heap::intern_symbol`](crate::Heap::intern_symbol) on this context's heap.
    #[inline]
    pub fn intern_symbol(&mut self, name: &str) -> Value<'gc> {
        let r = self.heap.borrow_mut().intern_symbol(name);
        self.brand(r)
    }

    /// [`Heap::is_any_bytevector`](crate::Heap::is_any_bytevector) on this context's heap.
    #[inline]
    pub fn is_any_bytevector(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_any_bytevector(tv.tagged())
    }

    /// [`Heap::is_bigint`](crate::Heap::is_bigint) on this context's heap.
    #[inline]
    pub fn is_bigint(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_bigint(tv.tagged())
    }

    /// [`Heap::is_bytevector`](crate::Heap::is_bytevector) on this context's heap.
    #[inline]
    pub fn is_bytevector(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_bytevector(tv.tagged())
    }

    /// [`Heap::is_callable`](crate::Heap::is_callable) on this context's heap.
    #[inline]
    pub fn is_callable(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_callable(tv.tagged())
    }

    /// [`Heap::is_complex`](crate::Heap::is_complex) on this context's heap.
    #[inline]
    pub fn is_complex(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_complex(tv.tagged())
    }

    /// [`Heap::is_continuation`](crate::Heap::is_continuation) on this context's heap.
    #[inline]
    pub fn is_continuation(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_continuation(tv.tagged())
    }

    /// [`Heap::is_ephemeron`](crate::Heap::is_ephemeron) on this context's heap.
    #[inline]
    pub fn is_ephemeron(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_ephemeron(tv.tagged())
    }

    /// [`Heap::is_exact_number`](crate::Heap::is_exact_number) on this context's heap.
    #[inline]
    pub fn is_exact_number(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_exact_number(tv.tagged())
    }

    /// [`Heap::is_exact_zero`](crate::Heap::is_exact_zero) on this context's heap.
    #[inline]
    pub fn is_exact_zero(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_exact_zero(tv.tagged())
    }

    /// [`Heap::is_exception`](crate::Heap::is_exception) on this context's heap.
    #[inline]
    pub fn is_exception(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_exception(tv.tagged())
    }

    /// [`Heap::is_identifier`](crate::Heap::is_identifier) on this context's heap.
    #[inline]
    pub fn is_identifier(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_identifier(tv.tagged())
    }

    /// [`Heap::is_inexact_number`](crate::Heap::is_inexact_number) on this context's heap.
    #[inline]
    pub fn is_inexact_number(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_inexact_number(tv.tagged())
    }

    /// [`Heap::is_integer_r7rs`](crate::Heap::is_integer_r7rs) on this context's heap.
    #[inline]
    pub fn is_integer_r7rs(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_integer_r7rs(tv.tagged())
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
        self.heap.borrow().is_list(tv.tagged())
    }

    /// [`Heap::is_named`](crate::Heap::is_named) on this context's heap.
    #[inline]
    pub fn is_named(&self, tv: Value<'gc>, name: &str) -> bool {
        self.heap.borrow().is_named(tv.tagged(), name)
    }

    /// [`Heap::is_number`](crate::Heap::is_number) on this context's heap.
    #[inline]
    pub fn is_number(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_number(tv.tagged())
    }

    /// [`Heap::is_numeric_zero_tv`](crate::Heap::is_numeric_zero_tv) on this context's heap.
    #[inline]
    pub fn is_numeric_zero_tv(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_numeric_zero_tv(tv.tagged())
    }

    /// [`Heap::is_procedure`](crate::Heap::is_procedure) on this context's heap.
    #[inline]
    pub fn is_procedure(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_procedure(tv.tagged())
    }

    /// [`Heap::is_promise`](crate::Heap::is_promise) on this context's heap.
    #[inline]
    pub fn is_promise(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_promise(tv.tagged())
    }

    /// [`Heap::default_prompt_tag`](crate::Heap::default_prompt_tag) on this context's heap.
    #[inline]
    pub fn default_prompt_tag(&mut self) -> Value<'gc> {
        let r = self.heap.borrow_mut().default_prompt_tag();
        self.brand(r)
    }

    /// [`Heap::prompt_tag_text`](crate::Heap::prompt_tag_text) on this context's heap.
    #[inline]
    pub fn prompt_tag_text(&self, tv: Value<'gc>) -> Option<String> {
        self.heap.borrow().prompt_tag_text(tv.tagged())
    }

    /// [`Heap::is_prompt_tag`](crate::Heap::is_prompt_tag) on this context's heap.
    #[inline]
    pub fn is_prompt_tag(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_prompt_tag(tv.tagged())
    }

    /// [`Heap::is_rational`](crate::Heap::is_rational) on this context's heap.
    #[inline]
    pub fn is_rational(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_rational(tv.tagged())
    }

    /// [`Heap::is_rational_r7rs`](crate::Heap::is_rational_r7rs) on this context's heap.
    #[inline]
    pub fn is_rational_r7rs(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_rational_r7rs(tv.tagged())
    }

    /// [`Heap::is_real`](crate::Heap::is_real) on this context's heap.
    #[inline]
    pub fn is_real(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_real(tv.tagged())
    }

    /// [`Heap::is_real_r7rs`](crate::Heap::is_real_r7rs) on this context's heap.
    #[inline]
    pub fn is_real_r7rs(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_real_r7rs(tv.tagged())
    }

    /// [`Heap::is_record`](crate::Heap::is_record) on this context's heap.
    #[inline]
    pub fn is_record(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_record(tv.tagged())
    }

    /// [`Heap::is_record_type`](crate::Heap::is_record_type) on this context's heap.
    #[inline]
    pub fn is_record_type(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_record_type(tv.tagged())
    }

    /// [`Heap::is_source_identifier`](crate::Heap::is_source_identifier) on this context's heap.
    #[inline]
    pub fn is_source_identifier(&self, value: Value<'gc>) -> bool {
        self.heap.borrow().is_source_identifier(value.tagged())
    }

    /// [`Heap::is_symbol`](crate::Heap::is_symbol) on this context's heap.
    #[inline]
    pub fn is_symbol(&self, tv: Value<'gc>) -> bool {
        self.heap.borrow().is_symbol(tv.tagged())
    }

    /// [`Heap::last_pause`](crate::Heap::last_pause) on this context's heap.
    #[inline]
    pub fn last_pause(&self) -> Duration {
        self.heap.borrow().last_pause()
    }

    /// [`Heap::lcm_many`](crate::Heap::lcm_many) on this context's heap.
    #[inline]
    pub fn lcm_many(&mut self, args: &[Value<'gc>]) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().lcm_many(Value::tagged_slice(args));
        r.map(|w| self.brand(w))
    }

    /// [`Heap::list_append`](crate::Heap::list_append) on this context's heap.
    #[inline]
    pub fn list_append(&mut self, first: Value<'gc>, second: Value<'gc>) -> Option<Value<'gc>> {
        let r = self
            .heap
            .borrow_mut()
            .list_append(first.tagged(), second.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::list_len`](crate::Heap::list_len) on this context's heap.
    #[inline]
    pub fn list_len(&self, tv: Value<'gc>) -> Option<usize> {
        self.heap.borrow().list_len(tv.tagged())
    }

    /// [`Heap::list_ref`](crate::Heap::list_ref) on this context's heap.
    #[inline]
    pub fn list_ref(&self, tv: Value<'gc>, index: usize) -> Option<Value<'gc>> {
        let r = self.heap.borrow().list_ref(tv.tagged(), index);
        r.map(|w| self.brand(w))
    }

    /// [`Heap::list_reverse`](crate::Heap::list_reverse) on this context's heap.
    #[inline]
    pub fn list_reverse(&mut self, tv: Value<'gc>) -> Option<Value<'gc>> {
        let r = self.heap.borrow_mut().list_reverse(tv.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::list_tail`](crate::Heap::list_tail) on this context's heap.
    #[inline]
    pub fn list_tail(&self, tv: Value<'gc>, n: usize) -> Option<Value<'gc>> {
        let r = self.heap.borrow().list_tail(tv.tagged(), n);
        r.map(|w| self.brand(w))
    }

    /// [`Heap::list_to_vec`](crate::Heap::list_to_vec) on this context's heap.
    #[inline]
    pub fn list_to_vec(&self, tv: Value<'gc>) -> Option<Vec<Value<'gc>>> {
        let r = self.heap.borrow().list_to_vec(tv.tagged());
        r.map(|v| self.brand_vec(v))
    }

    /// [`Heap::magnitude`](crate::Heap::magnitude) on this context's heap.
    #[inline]
    pub fn magnitude(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().magnitude(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::make_polar`](crate::Heap::make_polar) on this context's heap.
    #[inline]
    pub fn make_polar(
        &mut self,
        magnitude: Value<'gc>,
        angle: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self
            .heap
            .borrow_mut()
            .make_polar(magnitude.tagged(), angle.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::make_rectangular`](crate::Heap::make_rectangular) on this context's heap.
    #[inline]
    pub fn make_rectangular(
        &mut self,
        real: Value<'gc>,
        imag: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self
            .heap
            .borrow_mut()
            .make_rectangular(real.tagged(), imag.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::mmu`](crate::Heap::mmu) on this context's heap.
    #[inline]
    pub fn mmu(&self, ms: u64) -> Option<f64> {
        self.heap.borrow().mmu(ms)
    }

    /// [`Heap::namespaces`](crate::Heap::namespaces) on this context's heap.
    #[inline]
    pub fn namespaces(&self) -> usize {
        self.heap.borrow().namespaces()
    }

    /// [`Heap::numerator`](crate::Heap::numerator) on this context's heap.
    #[inline]
    pub fn numerator(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numerator(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_abs`](crate::Heap::numeric_abs) on this context's heap.
    #[inline]
    pub fn numeric_abs(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_abs(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_acos`](crate::Heap::numeric_acos) on this context's heap.
    #[inline]
    pub fn numeric_acos(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_acos(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_add`](crate::Heap::numeric_add) on this context's heap.
    #[inline]
    pub fn numeric_add(
        &mut self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_add(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_asin`](crate::Heap::numeric_asin) on this context's heap.
    #[inline]
    pub fn numeric_asin(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_asin(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_atan`](crate::Heap::numeric_atan) on this context's heap.
    #[inline]
    pub fn numeric_atan(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_atan(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_atan2`](crate::Heap::numeric_atan2) on this context's heap.
    #[inline]
    pub fn numeric_atan2(
        &mut self,
        y: Value<'gc>,
        x: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_atan2(y.tagged(), x.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_ceiling`](crate::Heap::numeric_ceiling) on this context's heap.
    #[inline]
    pub fn numeric_ceiling(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_ceiling(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_cos`](crate::Heap::numeric_cos) on this context's heap.
    #[inline]
    pub fn numeric_cos(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_cos(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_div`](crate::Heap::numeric_div) on this context's heap.
    #[inline]
    pub fn numeric_div(
        &mut self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_div(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_eq_cmp`](crate::Heap::numeric_eq_cmp) on this context's heap.
    #[inline]
    pub fn numeric_eq_cmp(&self, a: Value<'gc>, b: Value<'gc>) -> Result<bool, NumericError> {
        self.heap.borrow().numeric_eq_cmp(a.tagged(), b.tagged())
    }

    /// [`Heap::numeric_exp`](crate::Heap::numeric_exp) on this context's heap.
    #[inline]
    pub fn numeric_exp(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_exp(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_expt`](crate::Heap::numeric_expt) on this context's heap.
    #[inline]
    pub fn numeric_expt(
        &mut self,
        base: Value<'gc>,
        power: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self
            .heap
            .borrow_mut()
            .numeric_expt(base.tagged(), power.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_floor`](crate::Heap::numeric_floor) on this context's heap.
    #[inline]
    pub fn numeric_floor(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_floor(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_floor_quotient`](crate::Heap::numeric_floor_quotient) on this context's heap.
    #[inline]
    pub fn numeric_floor_quotient(
        &mut self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self
            .heap
            .borrow_mut()
            .numeric_floor_quotient(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_floor_remainder`](crate::Heap::numeric_floor_remainder) on this context's heap.
    #[inline]
    pub fn numeric_floor_remainder(
        &mut self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self
            .heap
            .borrow_mut()
            .numeric_floor_remainder(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_ge`](crate::Heap::numeric_ge) on this context's heap.
    #[inline]
    pub fn numeric_ge(&self, a: Value<'gc>, b: Value<'gc>) -> Result<bool, NumericError> {
        self.heap.borrow().numeric_ge(a.tagged(), b.tagged())
    }

    /// [`Heap::numeric_gt`](crate::Heap::numeric_gt) on this context's heap.
    #[inline]
    pub fn numeric_gt(&self, a: Value<'gc>, b: Value<'gc>) -> Result<bool, NumericError> {
        self.heap.borrow().numeric_gt(a.tagged(), b.tagged())
    }

    /// [`Heap::numeric_is_finite`](crate::Heap::numeric_is_finite) on this context's heap.
    #[inline]
    pub fn numeric_is_finite(&self, tv: Value<'gc>) -> Option<bool> {
        self.heap.borrow().numeric_is_finite(tv.tagged())
    }

    /// [`Heap::numeric_is_infinite`](crate::Heap::numeric_is_infinite) on this context's heap.
    #[inline]
    pub fn numeric_is_infinite(&self, tv: Value<'gc>) -> Option<bool> {
        self.heap.borrow().numeric_is_infinite(tv.tagged())
    }

    /// [`Heap::numeric_is_nan`](crate::Heap::numeric_is_nan) on this context's heap.
    #[inline]
    pub fn numeric_is_nan(&self, tv: Value<'gc>) -> Option<bool> {
        self.heap.borrow().numeric_is_nan(tv.tagged())
    }

    /// [`Heap::numeric_le`](crate::Heap::numeric_le) on this context's heap.
    #[inline]
    pub fn numeric_le(&self, a: Value<'gc>, b: Value<'gc>) -> Result<bool, NumericError> {
        self.heap.borrow().numeric_le(a.tagged(), b.tagged())
    }

    /// [`Heap::numeric_log`](crate::Heap::numeric_log) on this context's heap.
    #[inline]
    pub fn numeric_log(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_log(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_log_base`](crate::Heap::numeric_log_base) on this context's heap.
    #[inline]
    pub fn numeric_log_base(
        &mut self,
        x: Value<'gc>,
        base: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self
            .heap
            .borrow_mut()
            .numeric_log_base(x.tagged(), base.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_lt`](crate::Heap::numeric_lt) on this context's heap.
    #[inline]
    pub fn numeric_lt(&self, a: Value<'gc>, b: Value<'gc>) -> Result<bool, NumericError> {
        self.heap.borrow().numeric_lt(a.tagged(), b.tagged())
    }

    /// [`Heap::numeric_max`](crate::Heap::numeric_max) on this context's heap.
    #[inline]
    pub fn numeric_max(
        &mut self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_max(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_min`](crate::Heap::numeric_min) on this context's heap.
    #[inline]
    pub fn numeric_min(
        &mut self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_min(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_modulo`](crate::Heap::numeric_modulo) on this context's heap.
    #[inline]
    pub fn numeric_modulo(
        &mut self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self
            .heap
            .borrow_mut()
            .numeric_modulo(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_mul`](crate::Heap::numeric_mul) on this context's heap.
    #[inline]
    pub fn numeric_mul(
        &mut self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_mul(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_neg`](crate::Heap::numeric_neg) on this context's heap.
    #[inline]
    pub fn numeric_neg(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_neg(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_quotient`](crate::Heap::numeric_quotient) on this context's heap.
    #[inline]
    pub fn numeric_quotient(
        &mut self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self
            .heap
            .borrow_mut()
            .numeric_quotient(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_remainder`](crate::Heap::numeric_remainder) on this context's heap.
    #[inline]
    pub fn numeric_remainder(
        &mut self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self
            .heap
            .borrow_mut()
            .numeric_remainder(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_round`](crate::Heap::numeric_round) on this context's heap.
    #[inline]
    pub fn numeric_round(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_round(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_sin`](crate::Heap::numeric_sin) on this context's heap.
    #[inline]
    pub fn numeric_sin(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_sin(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_sqrt`](crate::Heap::numeric_sqrt) on this context's heap.
    #[inline]
    pub fn numeric_sqrt(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_sqrt(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_square`](crate::Heap::numeric_square) on this context's heap.
    #[inline]
    pub fn numeric_square(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_square(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_sub`](crate::Heap::numeric_sub) on this context's heap.
    #[inline]
    pub fn numeric_sub(
        &mut self,
        a: Value<'gc>,
        b: Value<'gc>,
    ) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_sub(a.tagged(), b.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_tan`](crate::Heap::numeric_tan) on this context's heap.
    #[inline]
    pub fn numeric_tan(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_tan(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::numeric_to_f64`](crate::Heap::numeric_to_f64) on this context's heap.
    #[inline]
    pub fn numeric_to_f64(&self, tv: Value<'gc>) -> Result<f64, NumericError> {
        self.heap.borrow().numeric_to_f64(tv.tagged())
    }

    /// [`Heap::numeric_truncate`](crate::Heap::numeric_truncate) on this context's heap.
    #[inline]
    pub fn numeric_truncate(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().numeric_truncate(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::open_file_ports`](crate::Heap::open_file_ports) on this context's heap.
    #[inline]
    pub fn open_file_ports(&self) -> usize {
        self.heap.borrow().open_file_ports()
    }

    /// [`Heap::port_entries`](crate::Heap::port_entries) on this context's heap.
    #[inline]
    pub fn port_entries(&self) -> usize {
        self.heap.borrow().port_entries()
    }

    /// [`Heap::pause_max`](crate::Heap::pause_max) on this context's heap.
    #[inline]
    pub fn pause_max(&self) -> Duration {
        self.heap.borrow().pause_max()
    }

    /// [`Heap::pause_total`](crate::Heap::pause_total) on this context's heap.
    #[inline]
    pub fn pause_total(&self) -> Duration {
        self.heap.borrow().pause_total()
    }

    /// [`Heap::promise_update`](crate::Heap::promise_update) on this context's heap.
    #[inline]
    pub fn promise_update(&mut self, outer: Value<'gc>, inner: Value<'gc>) {
        self.heap
            .borrow_mut()
            .promise_update(outer.tagged(), inner.tagged())
    }

    /// [`Heap::real_part`](crate::Heap::real_part) on this context's heap.
    #[inline]
    pub fn real_part(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().real_part(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::record_source`](crate::Heap::record_source) on this context's heap.
    #[inline]
    pub fn record_source(&mut self, value: Value<'gc>, location: SourceLocation) {
        self.heap
            .borrow_mut()
            .record_source(value.tagged(), location)
    }

    /// [`Heap::scope_sets`](crate::Heap::scope_sets) on this context's heap.
    #[inline]
    pub fn scope_sets(&self) -> usize {
        self.heap.borrow().scope_sets()
    }

    /// [`Heap::set_held`](crate::Heap::set_held) on this context's heap.
    #[inline]
    pub fn set_held(&self, handle: &Owned, value: Value<'gc>) {
        self.heap.borrow().set_held(handle, value.tagged())
    }

    /// [`Heap::spine`](crate::Heap::spine) on this context's heap, with the
    /// tail of an improper list as a value.
    #[inline]
    pub fn spine(&self, tv: Value<'gc>) -> (Vec<Value<'gc>>, SpineEnd<Value<'gc>>) {
        let (elements, end) = self.heap.borrow().spine(tv.tagged());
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
        self.heap.borrow().spine_is_circular(tv.tagged())
    }

    /// [`Heap::stats`](crate::Heap::stats) on this context's heap.
    #[inline]
    pub fn stats(&self) -> HeapStats {
        self.heap.borrow().stats()
    }

    /// [`Heap::string_append`](crate::Heap::string_append) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn string_append(&mut self, sources: &[Value<'gc>]) -> Value<'gc> {
        let r = (self.heap.borrow_mut()).string_append(Value::tagged_slice(sources));
        self.brand(r)
    }

    /// [`Heap::string_char`](crate::Heap::string_char) on this context's heap.
    #[inline]
    pub fn string_char(&self, ptr: Value<'gc>, index: usize) -> Option<char> {
        self.heap.borrow().string_char(ptr.tagged(), index)
    }

    /// [`Heap::string_copy`](crate::Heap::string_copy) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn string_copy(&mut self, source: Value<'gc>, range: Range<usize>) -> Value<'gc> {
        let r = self.heap.borrow_mut().string_copy(source.tagged(), range);
        self.brand(r)
    }

    /// [`Heap::string_char_len`](crate::Heap::string_char_len) on this context's heap.
    #[inline]
    pub fn string_char_len(&self, ptr: Value<'gc>) -> usize {
        self.heap.borrow().string_char_len(ptr.tagged())
    }

    /// [`Heap::string_set_char`](crate::Heap::string_set_char) on this context's heap.
    #[inline]
    pub fn string_set_char(&mut self, ptr: Value<'gc>, index: usize, ch: char) {
        self.heap
            .borrow_mut()
            .string_set_char(ptr.tagged(), index, ch)
    }

    /// [`Heap::tagged_value_hash`](crate::Heap::tagged_value_hash) on this context's heap.
    #[inline]
    pub fn tagged_value_hash(&self, tv: Value<'gc>) -> u64 {
        self.heap.borrow().tagged_value_hash(tv.tagged())
    }

    /// [`Heap::tagged_value_hash_identity`](crate::Heap::tagged_value_hash_identity) on this context's heap.
    #[inline]
    pub fn tagged_value_hash_identity(&self, tv: Value<'gc>) -> u64 {
        self.heap.borrow().tagged_value_hash_identity(tv.tagged())
    }

    /// [`Heap::tagged_values_equal`](crate::Heap::tagged_values_equal) on this context's heap.
    #[inline]
    pub fn tagged_values_equal(&self, a: Value<'gc>, b: Value<'gc>) -> bool {
        self.heap
            .borrow()
            .tagged_values_equal(a.tagged(), b.tagged())
    }

    /// [`Heap::to_exact`](crate::Heap::to_exact) on this context's heap.
    #[inline]
    pub fn to_exact(&mut self, a: Value<'gc>) -> Result<Value<'gc>, NumericError> {
        let r = self.heap.borrow_mut().to_exact(a.tagged());
        r.map(|w| self.brand(w))
    }

    /// [`Heap::to_inexact`](crate::Heap::to_inexact) on this context's heap.
    #[inline]
    pub fn to_inexact(&mut self, a: Value<'gc>) -> Value<'gc> {
        let r = self.heap.borrow_mut().to_inexact(a.tagged());
        self.brand(r)
    }

    /// [`Heap::track_environment`](crate::Heap::track_environment) on this context's heap.
    ///
    /// Deprecated (#831): it roots any environment of the heap, a frame
    /// included, on a type inside the embedding API's promise, and nothing
    /// calls it. `Heap::track_environment`, raw, stays for the deprecated
    /// `StandardPipeline`, and goes with it.
    #[deprecated(
        note = "use `Interpreter::new_environment`, which answers an environment held; this \
                roots any environment of the heap, a frame included, and goes at stage 5e (#831)"
    )]
    #[inline]
    pub fn track_environment(&self, env: &Rc<crate::environment::Environment>) {
        self.heap.borrow().track_environment(env)
    }

    /// [`Heap::try_pair`](crate::Heap::try_pair) on this context's heap.
    #[inline]
    pub fn try_pair(&self, tv: Value<'gc>) -> Option<(Value<'gc>, Value<'gc>)> {
        let r = self.heap.borrow().try_pair(tv.tagged());
        r.map(|(a, b)| (self.brand(a), self.brand(b)))
    }

    /// [`Heap::try_vector_len`](crate::Heap::try_vector_len) on this context's heap.
    #[inline]
    pub fn try_vector_len(&self, tv: Value<'gc>) -> Option<usize> {
        self.heap.borrow().try_vector_len(tv.tagged())
    }

    /// [`Heap::type_name`](crate::Heap::type_name) on this context's heap.
    #[inline]
    pub fn type_name(&self, tv: Value<'gc>) -> &'static str {
        self.heap.borrow().type_name(tv.tagged())
    }

    /// [`Heap::values_eq`](crate::Heap::values_eq) on this context's heap.
    #[inline]
    pub fn values_eq(&self, a: Value<'gc>, b: Value<'gc>) -> bool {
        self.heap.borrow().values_eq(a.tagged(), b.tagged())
    }

    /// [`Heap::values_eqv`](crate::Heap::values_eqv) on this context's heap.
    #[inline]
    pub fn values_eqv(&self, a: Value<'gc>, b: Value<'gc>) -> bool {
        self.heap.borrow().values_eqv(a.tagged(), b.tagged())
    }

    /// [`Heap::values_from`](crate::Heap::values_from) on this context's heap.
    #[inline]
    pub fn values_from(&mut self, values: Vec<Value<'gc>>) -> Value<'gc> {
        let r = self
            .heap
            .borrow_mut()
            .values_from(values.into_iter().map(Value::tagged).collect());
        self.brand(r)
    }

    /// [`Heap::vector_copy`](crate::Heap::vector_copy) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn vector_copy(&mut self, source: Value<'gc>, range: Range<usize>) -> Value<'gc> {
        let r = self.heap.borrow_mut().vector_copy(source.tagged(), range);
        self.brand(r)
    }

    /// [`Heap::vector_append`](crate::Heap::vector_append) on this context's heap.
    #[inline]
    #[track_caller]
    pub fn vector_append(&mut self, sources: &[Value<'gc>]) -> Value<'gc> {
        let r = self
            .heap
            .borrow_mut()
            .vector_append(Value::tagged_slice(sources));
        self.brand(r)
    }

    /// [`Heap::vector_len`](crate::Heap::vector_len) on this context's heap.
    #[inline]
    pub fn vector_len(&self, ptr: Value<'gc>) -> usize {
        self.heap.borrow().vector_len(ptr.tagged())
    }

    /// [`Heap::vector_ref`](crate::Heap::vector_ref) on this context's heap.
    #[inline]
    pub fn vector_ref(&self, ptr: Value<'gc>, index: usize) -> Value<'gc> {
        let r = self.heap.borrow().vector_ref(ptr.tagged(), index);
        self.brand(r)
    }

    /// [`Heap::wait_high_water`](crate::Heap::wait_high_water) on this context's heap.
    #[inline]
    pub fn wait_high_water(&self) -> HighWater {
        self.heap.borrow().wait_high_water()
    }

    /// [`Heap::wait_time_max`](crate::Heap::wait_time_max) on this context's heap.
    #[inline]
    pub fn wait_time_max(&self) -> Duration {
        self.heap.borrow().wait_time_max()
    }
}
