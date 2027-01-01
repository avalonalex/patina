//! Debug formatting utilities for macro hygiene debugging
//!
//! This module provides scope-aware formatting of TaggedValues to help debug macro
//! expansion and hygiene issues. When enabled, identifiers are displayed with
//! their scope sets, making it possible to trace how hygiene is being applied.
//!
//! ## Example Output
//!
//! Normal display: `(let ((temp x)) (if temp temp (my-or y)))`
//!
//! Debug display:  `(let{S3} ((temp{S3} x{S1,S2})) (if{S3} temp{S3} temp{S3} (my-or y{S1,S2})))`
//!
//! This makes it clear which identifiers came from the macro template (have S3)
//! versus which came from the use site (have S1,S2 but not S3).

use crate::heap::{Heap, HeapObjectType};
use crate::tagged_value::TaggedValue;
use rustc_hash::{FxHashMap, FxHashSet};
use std::fmt::Write;

/// Render a name with its invisible characters spelled out.
///
/// A leading BOM, a zero-width space, a soft hyphen, a bidi control or a C1
/// control all lex as part of an identifier — chibi's any-character-above-
/// ASCII rule, which Patina follows — so `unbound variable: ` could name a
/// variable that renders as nothing at all, or as something that reads
/// exactly like a name that *is* bound. Diagnostics say `\u{200b}` for those
/// rather than printing them (audit F5).
///
/// Everything a reader can actually see is left alone, so the common case
/// allocates nothing.
pub fn escape_invisible(name: &str) -> std::borrow::Cow<'_, str> {
    fn is_invisible(c: char) -> bool {
        matches!(c,
            '\u{00ad}'                  // soft hyphen
            | '\u{200b}'..='\u{200f}'   // zero-width space … RLM
            | '\u{2028}'..='\u{202e}'   // line/para separators, bidi embedding
            | '\u{2060}'..='\u{2064}'   // word joiner, invisible operators
            | '\u{2066}'..='\u{2069}'   // bidi isolates
            | '\u{feff}'                // BOM / zero-width no-break space
            | '\u{0080}'..='\u{009f}'   // C1 controls
        ) || c.is_control()
    }
    if !name.chars().any(is_invisible) {
        return std::borrow::Cow::Borrowed(name);
    }
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if is_invisible(c) {
            let _ = write!(out, "\\u{{{:04x}}}", c as u32);
        } else {
            out.push(c);
        }
    }
    std::borrow::Cow::Owned(out)
}

/// Format a TaggedValue for display (without scope annotations)
///
/// Identifiers are shown as plain names without scope sets. A circular value
/// is written with datum labels, as `write` writes it: `#0=(1 2 . #0#)`.
pub fn format_tagged(tv: TaggedValue, heap: &Heap) -> String {
    let mut buf = String::new();
    format_tagged_impl(tv, heap, &mut buf, &mut Printer::new(tv, heap, false));
    buf
}

/// `tv` written [`BRIEF_DEPTH`] lists deep and [`BRIEF_WIDTH`] elements long
/// at most, with `…` for the rest: how a diagnostic names a form that may be
/// as deep as the code it sits in, or as long (#617). [`format_tagged`] would
/// write all of it, and its recursion on each element is as deep as the form.
///
/// A cycle needs no labels here: a spine is cut at [`BRIEF_WIDTH`] elements
/// and an element at [`BRIEF_DEPTH`] lists, so the walk ends either way.
pub fn format_tagged_brief(tv: TaggedValue, heap: &Heap) -> String {
    let mut buf = String::new();
    format_brief(tv, heap, BRIEF_DEPTH, &mut buf);
    buf
}

/// How many lists deep [`format_tagged_brief`] writes.
const BRIEF_DEPTH: usize = 3;

/// How many elements of a list or vector [`format_tagged_brief`] writes.
const BRIEF_WIDTH: usize = 4;

fn format_brief(tv: TaggedValue, heap: &Heap, depth: usize, buf: &mut String) {
    let open = if tv.is_pair() {
        "("
    } else if tv.is_vector() {
        "#("
    } else {
        buf.push_str(&format_tagged(tv, heap));
        return;
    };
    buf.push_str(open);
    if depth == 0 {
        buf.push_str("…)");
        return;
    }
    if tv.is_vector() {
        let elements = heap.vector_elements(tv);
        for (i, element) in elements.iter().take(BRIEF_WIDTH).enumerate() {
            if i > 0 {
                buf.push(' ');
            }
            format_brief(element, heap, depth - 1, buf);
        }
        if elements.len() > BRIEF_WIDTH {
            buf.push_str(" …");
        }
        buf.push(')');
        return;
    }
    let mut rest = tv;
    for i in 0.. {
        if i == BRIEF_WIDTH {
            buf.push_str(" …");
            break;
        }
        let (car, cdr) = heap.get_pair(rest);
        if i > 0 {
            buf.push(' ');
        }
        format_brief(car, heap, depth - 1, buf);
        if cdr.is_pair() {
            rest = cdr;
            continue;
        }
        if cdr != TaggedValue::NULL {
            buf.push_str(" . ");
            format_brief(cdr, heap, depth - 1, buf);
        }
        break;
    }
    buf.push(')');
}

/// Format a TaggedValue with full scope information for debugging
///
/// Identifiers are annotated with their scope sets for hygiene debugging.
pub fn format_tagged_with_scopes(tv: TaggedValue, heap: &Heap) -> String {
    let mut buf = String::new();
    format_tagged_impl(tv, heap, &mut buf, &mut Printer::new(tv, heap, true));
    buf
}

/// What one call of the formatter carries down: whether to show scopes, and
/// the datum labels of a circular value.
///
/// **Why labels (#457).** This formatter is not only for debugging: the REPL
/// echoes every result through it, `syntax-error` prints its irritants with
/// it, and primitives name a bad argument with it. It had no cycle check, so
/// each of those never returned on a circular value — the REPL stopped
/// reading input, and `(bitwise-and xs 1)` hung inside the `guard` that
/// should have caught its type error. A node reached again from inside
/// itself is labelled as `write` labels it (R7RS 2.4); acyclic output is
/// unchanged, shared structure included, which is printed in full each time
/// as `write` prints it.
struct Printer {
    with_scopes: bool,
    /// The nodes a cycle returns to, by their bits.
    cyclic: FxHashSet<u64>,
    /// The label each has been given, in the order they were first printed.
    labels: FxHashMap<u64, usize>,
}

impl Printer {
    fn new(tv: TaggedValue, heap: &Heap, with_scopes: bool) -> Self {
        let mut budget = CycleSearch::BUDGET;
        let cyclic = if CycleSearch::finishes_within(tv, heap, &mut budget) {
            FxHashSet::default()
        } else {
            let mut search = CycleSearch::default();
            search.visit(tv, heap);
            search.cyclic
        };
        Printer {
            with_scopes,
            cyclic,
            labels: FxHashMap::default(),
        }
    }

    /// Write `#n#` and answer `true` if `tv` has been labelled already;
    /// otherwise, if a cycle returns to it, write `#n=` before it is printed.
    fn label(&mut self, tv: TaggedValue, buf: &mut String) -> bool {
        // Nearly every value has no cycle, and then this is every node's cost.
        if self.cyclic.is_empty() {
            return false;
        }
        let key = tv.raw_bits();
        if !self.cyclic.contains(&key) {
            return false;
        }
        if let Some(n) = self.labels.get(&key) {
            write!(buf, "#{n}#").unwrap();
            return true;
        }
        let n = self.labels.len();
        self.labels.insert(key, n);
        write!(buf, "#{n}=").unwrap();
        false
    }

    fn is_cyclic(&self, tv: TaggedValue) -> bool {
        !self.cyclic.is_empty() && self.cyclic.contains(&tv.raw_bits())
    }
}

/// A depth-first search for the nodes a cycle returns to: a node met again
/// while it is still on the path from the root.
///
/// A list's spine is walked in a loop, not by recursing on each cdr, so a
/// long list costs no stack here — the same shape the printer has. Its pairs
/// stay on the path until the whole list is done, since an element can lead
/// back to any of them.
#[derive(Default)]
struct CycleSearch {
    on_path: FxHashSet<u64>,
    done: FxHashSet<u64>,
    cyclic: FxHashSet<u64>,
}

impl CycleSearch {
    /// How many compound nodes the cheap walk visits before giving up.
    const BUDGET: usize = 1024;

    /// Whether a plain walk of `tv` — every node, as the printer visits them
    /// — ends before `budget` compound nodes. If it does, `tv` has no cycle,
    /// since a walk into a cycle never ends; if not, `tv` is circular or
    /// merely large, and [`CycleSearch::visit`] tells which.
    ///
    /// The search allocates two sets and hashes every node, and a value
    /// printed here is nearly always small and acyclic. The macro matcher
    /// formats its input on every failed attempt at a rule, so paying for
    /// the search on each call made `cond`- and `case`-heavy desugaring 15%
    /// slower. This walk allocates nothing. Measured 2026-09-23, best of 9
    /// interleaved: 1% on a loop that only desugars such forms, and nothing
    /// on chibi's R7RS suite.
    fn finishes_within(tv: TaggedValue, heap: &Heap, budget: &mut usize) -> bool {
        let mut current = tv;
        while Self::has_children(current, heap) {
            if *budget == 0 {
                return false;
            }
            *budget -= 1;
            if current.is_pair() {
                if !Self::finishes_within(heap.car(current), heap, budget) {
                    return false;
                }
                current = heap.cdr(current);
                continue;
            }
            if current.is_vector() {
                for i in 0..heap.vector_len(current) {
                    if !Self::finishes_within(heap.vector_ref(current, i), heap, budget) {
                        return false;
                    }
                }
            } else {
                if let Some(vals) = heap.get_values(current) {
                    for val in vals.iter() {
                        if !Self::finishes_within(val, heap, budget) {
                            return false;
                        }
                    }
                } else if let Some(content) = heap.read_mutable_cell(current)
                    && !Self::finishes_within(content, heap, budget)
                {
                    return false;
                }
            }
            return true;
        }
        true
    }

    /// Whether a cycle can pass through `tv`: the nodes the printer recurses
    /// into.
    fn has_children(tv: TaggedValue, heap: &Heap) -> bool {
        tv.is_pair()
            || tv.is_vector()
            || (tv.is_object()
                && matches!(
                    heap.get_object_type(tv),
                    HeapObjectType::Values | HeapObjectType::MutableCell
                ))
    }

    /// `false` when `tv` needs no visit: seen before, or closing a cycle —
    /// which is recorded.
    fn enter(&mut self, tv: TaggedValue) -> bool {
        let key = tv.raw_bits();
        if self.on_path.contains(&key) {
            self.cyclic.insert(key);
            return false;
        }
        if self.done.contains(&key) {
            return false;
        }
        self.on_path.insert(key);
        true
    }

    fn leave(&mut self, tv: TaggedValue) {
        let key = tv.raw_bits();
        self.on_path.remove(&key);
        self.done.insert(key);
    }

    fn visit(&mut self, tv: TaggedValue, heap: &Heap) {
        if !Self::has_children(tv, heap) {
            return;
        }
        // The value can be code a diagnostic names, as deep as the limit on
        // code, or data deeper still: grown as it goes (#617).
        crate::walk::ensure_sufficient_stack(|| self.visit_node(tv, heap));
    }

    /// [`Self::visit`] for a node with children.
    fn visit_node(&mut self, tv: TaggedValue, heap: &Heap) {
        if tv.is_pair() {
            let mut spine = Vec::new();
            let mut current = tv;
            while current.is_pair() && self.enter(current) {
                spine.push(current);
                self.visit(heap.car(current), heap);
                current = heap.cdr(current);
            }
            if !current.is_pair() {
                self.visit(current, heap);
            }
            for pair in spine {
                self.leave(pair);
            }
            return;
        }
        if !self.enter(tv) {
            return;
        }
        if tv.is_vector() {
            for i in 0..heap.vector_len(tv) {
                self.visit(heap.vector_ref(tv, i), heap);
            }
        } else {
            if let Some(vals) = heap.get_values(tv) {
                for val in vals.iter() {
                    self.visit(val, heap);
                }
            } else if let Some(content) = heap.read_mutable_cell(tv) {
                self.visit(content, heap);
            }
        }
        self.leave(tv);
    }
}

/// Append a real's external representation for writers and `number->string`.
///
/// Preserve signed zero, spell infinities/NaN as Scheme numbers, and retain a
/// decimal point so finite values are visibly inexact. Nonzero magnitudes
/// outside [1e-4, 1e15) use scientific notation with a signed exponent.
///
/// This is Patina's existing `number->string` policy, shared since #219 so
/// datum writers and REPL output cannot drift from it. Chibi, Gauche and Chez
/// also agree internally, but use different thresholds and exponent spellings.
pub fn format_real(r: f64, buf: &mut String) {
    if r.is_infinite() {
        if r.is_sign_positive() {
            buf.push_str("+inf.0");
        } else {
            buf.push_str("-inf.0");
        }
    } else if r.is_nan() {
        buf.push_str("+nan.0");
    } else if r != 0.0 && !(1e-4..1e15).contains(&r.abs()) {
        // Rust supplies the shortest round-tripping mantissa. Normalize its
        // spelling without adding significant digits or rounding it again.
        let scientific = format!("{r:e}");
        let (mantissa, exponent) = scientific.split_once('e').expect("LowerExp exponent");
        buf.push_str(mantissa);
        if !mantissa.contains('.') {
            buf.push_str(".0");
        }
        buf.push('e');
        if !exponent.starts_with(['-', '+']) {
            buf.push('+');
        }
        buf.push_str(exponent);
    } else if r.fract() == 0.0 {
        write!(buf, "{:.1}", r).unwrap();
    } else {
        write!(buf, "{}", r).unwrap();
    }
}

/// Format a complex number from its real and imaginary TaggedValue parts
fn format_complex(real: TaggedValue, imag: TaggedValue, heap: &Heap, buf: &mut String) {
    // Format parts into temporary strings so we can inspect them
    let real_str = format_tagged(real, heap);
    let imag_str = format_tagged(imag, heap);

    // Asked of the values, not of their spelling: `"0.0"` is a zero but an
    // *inexact* one, and dropping it writes a different number — `+2.0i` and
    // `1.0` read back with exact zero parts. This is the formatter the REPL
    // prints results with, so it has to agree with `write` and
    // `number->string`, which ask `Heap::is_exact_zero` too.
    let real_is_zero = heap.is_exact_zero(real);
    let imag_is_zero = heap.is_exact_zero(imag);

    if real_is_zero && imag_is_zero {
        buf.push('0');
    } else if real_is_zero {
        // Pure imaginary
        if imag_str == "1" {
            buf.push_str("+i");
        } else if imag_str == "-1" {
            buf.push_str("-i");
        } else if imag_str.starts_with('-') || imag_str.starts_with('+') {
            write!(buf, "{}i", imag_str).unwrap();
        } else {
            write!(buf, "+{}i", imag_str).unwrap();
        }
    } else if imag_is_zero {
        buf.push_str(&real_str);
    } else if imag_str == "1" {
        write!(buf, "{}+i", real_str).unwrap();
    } else if imag_str == "-1" {
        write!(buf, "{}-i", real_str).unwrap();
    } else if imag_str.starts_with('-') || imag_str.starts_with('+') {
        write!(buf, "{}{}i", real_str, imag_str).unwrap();
    } else {
        write!(buf, "{}+{}i", real_str, imag_str).unwrap();
    }
}

/// Format the heap object `tv` names, by its kind (`HeapObjectType`, which
/// the heap answers from an exhaustive match of its own), each kind read
/// through its accessor. It matched on the object itself, lent by the heap,
/// until 5a.0.5 (#1053): a kind laid out in a block has no enum to lend.
fn format_object(tv: TaggedValue, heap: &Heap, buf: &mut String, printer: &mut Printer) {
    const READ: &str = "an object of the kind the heap said it is";
    match heap.get_object_type(tv) {
        HeapObjectType::BigInt => write!(buf, "{}", heap.get_bigint(tv).expect(READ)).unwrap(),
        HeapObjectType::Rational => write!(buf, "{}", heap.get_rational(tv).expect(READ)).unwrap(),
        HeapObjectType::Real => format_real(heap.get_real(tv).expect(READ), buf),
        HeapObjectType::Complex => {
            let (real, imag) = heap.get_complex(tv).expect(READ);
            format_complex(real, imag, heap, buf)
        }
        HeapObjectType::Symbol => buf.push_str(heap.get_symbol_name(tv).expect(READ)),
        HeapObjectType::Ephemeron => buf.push_str("#<ephemeron>"),
        HeapObjectType::Identifier => {
            let (name, scopes) = heap.get_identifier_data(tv).expect(READ);
            buf.push_str(name);
            if printer.with_scopes && !scopes.is_empty() {
                write!(buf, "{}", scopes).unwrap();
            }
        }
        HeapObjectType::Syntax => match heap.syntax_name(tv) {
            Some(name) => write!(buf, "#<syntax {name}>").unwrap(),
            None => buf.push_str("#<syntax>"),
        },
        // Space-separated, not Rust's `{:?}` — that printed `#u8([1, 2])`,
        // which is not Scheme, in the one place this formatter is
        // user-facing: the REPL echoes results through `format_tagged`.
        HeapObjectType::Bytevector => {
            buf.push_str("#u8(");
            for i in 0..heap.bytevector_len(tv).expect(READ) {
                if i > 0 {
                    buf.push(' ');
                }
                write!(buf, "{}", heap.bytevector_u8_ref(tv, i).expect(READ)).unwrap();
            }
            buf.push(')');
        }
        // The message alone, where `display` and `write` also print the
        // irritants. Chosen when this formatter had no cycle detection, so
        // that `(error "cycle" xs)` with a circular `xs` could not hang it;
        // it has labels now (#457), and the choice stands on its own — an
        // irritant list can be long, and this is a one-line summary.
        HeapObjectType::Exception => {
            let message = heap.exception_message(tv).expect(READ);
            write!(buf, "#<error-object: {}>", message).unwrap()
        }
        HeapObjectType::Procedure => {
            use crate::procedure::Procedure;
            let p = heap.get_procedure(tv).expect(READ);
            let Procedure::Primitive { qualified_name, .. } = p.as_ref();
            // qualified_name is "library/name", display as "library:name"
            if let Some(pos) = qualified_name.find('/') {
                write!(
                    buf,
                    "#<procedure:{}:{}>",
                    &qualified_name[..pos],
                    &qualified_name[pos + 1..]
                )
                .unwrap()
            } else {
                write!(buf, "#<procedure:{}>", qualified_name).unwrap()
            }
        }
        HeapObjectType::Closure => buf.push_str("#<procedure>"),
        // Cloned out of the heap's `PortTable`, and formatted after the
        // table's access has ended.
        HeapObjectType::Port => write!(buf, "{}", heap.get_port(tv).expect(READ)).unwrap(),
        // Its body cloned out of the host payload table (#1026), and
        // formatted after the table's access has ended.
        HeapObjectType::Macro => {
            write!(buf, "#<macro:{}>", heap.get_macro(tv).expect(READ).name).unwrap()
        }
        // Reachable from macro-debug output and from the residual cases in
        // `patina-tests/tests/syntax_as_a_value.rs` — a marker no longer
        // survives an ordinary variable reference. Prints its canonical
        // spelling, not the name it was reached by, so a `begin` imported as
        // `blk` is still visibly `begin`.
        HeapObjectType::CoreSyntax => {
            write!(buf, "#<syntax:{}>", heap.get_core_syntax(tv).expect(READ)).unwrap()
        }
        HeapObjectType::RecordType => {
            let name = heap.record_type_name(tv).unwrap_or("");
            write!(buf, "#<record-type {name}>").unwrap()
        }
        // Its type's name, read through the type's object (4g.4, #1022).
        HeapObjectType::Record => {
            let record_type = heap.record_type_of(tv).expect(READ);
            let name = heap.record_type_name(record_type).unwrap_or("");
            write!(buf, "#<record {name}>").unwrap()
        }
        HeapObjectType::Continuation => buf.push_str("#<continuation>"),
        HeapObjectType::Parameter => buf.push_str("#<parameter>"),
        HeapObjectType::Promise => buf.push_str("#<promise>"),
        // Internal: a promise's box, which no program holds.
        HeapObjectType::PromiseBox => buf.push_str("#<promise-box>"),
        HeapObjectType::GlobalCell => buf.push_str("#<binding-cell>"),
        HeapObjectType::BindingRecord => buf.push_str("#<binding-record>"),
        HeapObjectType::Values => {
            let count = heap.get_values(tv).expect(READ).len();
            for i in 0..count {
                if i > 0 {
                    buf.push('\n');
                }
                let val = heap.get_values(tv).expect(READ).at(i);
                format_tagged_impl(val, heap, buf, printer);
            }
        }
        HeapObjectType::Environment => buf.push_str("#<environment>"),
        HeapObjectType::PromptTag => {
            let (id, name) = heap.prompt_tag_parts(tv).expect(READ);
            let name = heap.get_symbol_name(name).unwrap_or("?");
            write!(buf, "#<prompt-tag:{name}/{id}>").unwrap()
        }
        HeapObjectType::LabelPlaceholder => write!(
            buf,
            "#<label-placeholder:{}>",
            heap.label_placeholder(tv).expect(READ)
        )
        .unwrap(),
        // Reserved since 5c.4: a VM closure is a `0101` word, which
        // `format_vm_closure` writes.
        HeapObjectType::VmClosure => buf.push_str("#<object>"),
        HeapObjectType::VmCode => {
            write!(buf, "#<code:{}>", heap.vm_code_unit(tv).expect(READ) as u32).unwrap()
        }
        HeapObjectType::MutableCell => {
            buf.push_str("#<cell:");
            let content = heap.read_mutable_cell(tv).expect(READ);
            format_tagged_impl(content, heap, buf, printer);
            buf.push('>');
        }
        // Unnumbered, as the tree-walker's is: until 4e.5 (#945) the number
        // was the key of the VM's side table, which went with the tables.
        HeapObjectType::VmContinuation => buf.push_str("#<continuation>"),
        HeapObjectType::VmDelimitedContinuation => buf.push_str("#<delimited-continuation>"),
        HeapObjectType::Free => buf.push_str("#<gc-freed-slot>"),
        // Reserved: no object has this type (#930).
        HeapObjectType::Library => buf.push_str("#<object>"),
    }
}

/// Unified recursive formatter for TaggedValue
///
/// A value it writes can be code a diagnostic names, as deep as the limit on
/// code — `syntax-error`'s irritants — or data deeper still, so it grows its
/// stack as it goes (#617).
fn format_tagged_impl(tv: TaggedValue, heap: &Heap, buf: &mut String, printer: &mut Printer) {
    crate::walk::ensure_sufficient_stack(|| format_tagged_node(tv, heap, buf, printer));
}

/// [`format_tagged_impl`] for one value.
fn format_tagged_node(tv: TaggedValue, heap: &Heap, buf: &mut String, printer: &mut Printer) {
    if printer.label(tv, buf) {
        return;
    }

    // Immediate values
    if tv.is_fixnum() {
        write!(buf, "{}", tv.as_fixnum_unchecked()).unwrap();
        return;
    }
    if tv == TaggedValue::TRUE {
        buf.push_str("#t");
        return;
    }
    if tv == TaggedValue::FALSE {
        buf.push_str("#f");
        return;
    }
    if tv == TaggedValue::NULL {
        buf.push_str("()");
        return;
    }
    if tv.is_char() {
        let c = tv.as_char_unchecked();
        write!(buf, "#\\{}", c).unwrap();
        return;
    }
    if tv == TaggedValue::EOF {
        buf.push_str("#<eof>");
        return;
    }
    if tv == TaggedValue::UNSPECIFIED {
        buf.push_str("#<unspecified>");
        return;
    }
    if tv == TaggedValue::DEAD_SLOT {
        // A retired VM register's fill, in a check build (#625).
        buf.push_str("#<dead>");
        return;
    }

    // Native pairs
    if tv.is_pair() {
        buf.push('(');
        format_tagged_list(tv, heap, buf, printer);
        buf.push(')');
        return;
    }

    // Native strings
    if tv.is_string() {
        let s = heap.get_string_as_utf8(tv);
        write!(buf, "\"{}\"", s).unwrap();
        return;
    }

    // Native vectors
    if tv.is_vector() {
        buf.push_str("#(");
        let len = heap.vector_len(tv);
        for i in 0..len {
            if i > 0 {
                buf.push(' ');
            }
            format_tagged_impl(heap.vector_ref(tv, i), heap, buf, printer);
        }
        buf.push(')');
        return;
    }

    // VM closures, in the blocks with their own tag since 5c.4 (#1055)
    if tv.is_closure() {
        format_vm_closure(tv, heap, buf);
        return;
    }

    if let Some(real) = tv.as_immediate_flonum() {
        format_real(real, buf);
        return;
    }

    // Object types
    if tv.is_object() {
        format_object(tv, heap, buf, printer);
        return;
    }

    // Other unknown tags
    buf.push_str("#<object>");
}

/// A VM closure, by the VM's `CodeObjectId`, its descriptor's unit (#942):
/// its slot in the low half and its generation in the high, printed as the
/// VM's traces print it. Read from the descriptor, which the closure keeps
/// alive (#943).
fn format_vm_closure(tv: TaggedValue, heap: &Heap, buf: &mut String) {
    let unit = heap
        .get_vm_closure_code(tv)
        .and_then(|code| heap.vm_code_unit(code))
        .filter(|&unit| unit != Heap::RELEASED_VM_CODE_UNIT);
    match unit.map(|unit| (unit as u32, (unit >> 32) as u32)) {
        Some((slot, 0)) => write!(buf, "#<procedure:{slot}>").unwrap(),
        Some((slot, generation)) => write!(buf, "#<procedure:{slot}.{generation}>").unwrap(),
        None => buf.push_str("#<procedure>"),
    }
}

/// Format tagged list contents, handling dotted lists
///
/// A pair in the spine that a cycle returns to is written as a dotted tail,
/// so that its label has somewhere to go: `(1 2 . #0#)`.
fn format_tagged_list(tv: TaggedValue, heap: &Heap, buf: &mut String, printer: &mut Printer) {
    let mut current = tv;
    let mut first = true;

    loop {
        if current == TaggedValue::NULL {
            break;
        }
        if current.is_pair() && (first || !printer.is_cyclic(current)) {
            let car = heap.car(current);
            let cdr = heap.cdr(current);
            if !first {
                buf.push(' ');
            }
            first = false;
            format_tagged_impl(car, heap, buf, printer);
            current = cdr;
        } else {
            // Dotted list tail
            buf.push_str(" . ");
            format_tagged_impl(current, heap, buf, printer);
            break;
        }
    }
}

#[cfg(test)]
mod real_spelling_tests {
    use super::{format_real, format_tagged};
    use crate::heap::Heap;

    #[test]
    fn reals_use_the_number_to_string_spelling_including_in_the_repl() {
        let heap = Heap::new();
        for (value, expected) in [
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1e-4, "0.0001"),
            (1e-5, "1.0e-5"),
            (-1e-5, "-1.0e-5"),
            (1e14, "100000000000000.0"),
            (1e15, "1.0e+15"),
            (-1e21, "-1.0e+21"),
            (1e100, "1.0e+100"),
            (f64::MAX, "1.7976931348623157e+308"),
            (f64::MIN_POSITIVE, "2.2250738585072014e-308"),
            (f64::from_bits(1), "5.0e-324"),
            (f64::INFINITY, "+inf.0"),
            (f64::NEG_INFINITY, "-inf.0"),
            (f64::NAN, "+nan.0"),
            (-f64::NAN, "+nan.0"),
        ] {
            let mut out = String::from("prefix:");
            format_real(value, &mut out);
            assert_eq!(out, format!("prefix:{expected}"));
            let value = heap.alloc_real(value);
            assert_eq!(format_tagged(value, &heap), expected);
        }
    }

    #[test]
    fn finite_spelling_preserves_bits_across_all_binary_exponents() {
        // Exercise both signs, zeros, subnormals, and mantissas on either
        // side of a rounding boundary for every finite binary exponent.
        for exponent in 0..2047_u64 {
            for fraction in [0, 1, (1 << 51) - 1, 1 << 51, (1 << 52) - 1] {
                for sign in [0, 1 << 63] {
                    let bits = sign | (exponent << 52) | fraction;
                    let mut out = String::new();
                    format_real(f64::from_bits(bits), &mut out);
                    assert_eq!(out.parse::<f64>().unwrap().to_bits(), bits, "{out}");
                }
            }
        }
    }
}

#[cfg(test)]
mod complex_spelling_tests {
    use super::format_tagged;
    use crate::heap::Heap;

    /// The REPL prints results through `format_tagged`, so it has to spell a
    /// complex number the way `write` and `number->string` do.
    ///
    /// A zero part may be dropped only when it is *exact*: `+2.0i` and `1.0`
    /// read back with exact zero parts, so using them for
    /// `(make-rectangular 0.0 2.0)` or `1.0+0.0i` names a different number.
    /// This formatter decided by comparing the formatted string against "0.0",
    /// which cannot see the difference, and so kept printing `+2.0i` after the
    /// other two writers had stopped.
    #[test]
    fn a_zero_part_is_dropped_only_when_exact() {
        let heap = Heap::new();
        let cases = [
            (0.0_f64, 2.0_f64, "0.0+2.0i"),
            (1.0, 0.0, "1.0+0.0i"),
            (1.0, 2.0, "1.0+2.0i"),
            (0.0, -2.0, "0.0-2.0i"),
            (1e21, -1e-7, "1.0e+21-1.0e-7i"),
        ];
        for (re, im, expected) in cases {
            let r = heap.alloc_real(re);
            let i = heap.alloc_real(im);
            let z = heap.alloc_complex(r, i);
            assert_eq!(format_tagged(z, &heap), expected, "for {re}+{im}i");
        }

        // Exact zeros still drop, which is what makes the short forms mean
        // what they say.
        let zero = crate::TaggedValue::fixnum(0);
        let two = heap.alloc_real(2.0);
        let z = heap.alloc_complex(zero, two);
        assert_eq!(format_tagged(z, &heap), "+2.0i");
    }
}

/// Datum labels for circular values (#457). Each expected string is what
/// chibi 0.12, Gauche 0.9.15 and Patina's own `write` print for the same
/// value, measured 2026-09-23.
#[cfg(test)]
mod cycle_tests {
    use super::format_tagged;
    use crate::TaggedValue;
    use crate::heap::Heap;

    fn fx(n: i64) -> TaggedValue {
        TaggedValue::fixnum(n)
    }

    /// `(1 2)` with its last cdr pointed back at its head.
    fn circular_list(heap: &Heap) -> TaggedValue {
        let xs = heap.list_from_iter([fx(1), fx(2)]);
        let last = heap.cdr(xs);
        heap.set_cdr(last, xs);
        xs
    }

    #[test]
    fn a_circular_list_is_labelled() {
        let heap = Heap::new();
        let xs = circular_list(&heap);
        assert_eq!(format_tagged(xs, &heap), "#0=(1 2 . #0#)");
    }

    #[test]
    fn a_second_reference_to_a_labelled_node_is_its_label() {
        let heap = Heap::new();
        let xs = circular_list(&heap);
        let v = heap.alloc_vector(vec![xs, xs]);
        assert_eq!(format_tagged(v, &heap), "#(#0=(1 2 . #0#) #0#)");
    }

    #[test]
    fn a_cycle_into_the_middle_of_a_list_breaks_the_spine_there() {
        let heap = Heap::new();
        let xs = circular_list(&heap);
        let a = heap.intern_symbol("a");
        let outer = heap.alloc_pair(a, xs);
        assert_eq!(format_tagged(outer, &heap), "(a . #0=(1 2 . #0#))");
        let wrapped = heap.list_from_iter([a, xs]);
        assert_eq!(format_tagged(wrapped, &heap), "(a #0=(1 2 . #0#))");
    }

    #[test]
    fn cycles_through_a_car_and_through_a_vector() {
        let heap = Heap::new();
        let q = heap.intern_symbol("q");
        let z = heap.alloc_pair(q, TaggedValue::NULL);
        heap.set_car(z, z);
        assert_eq!(format_tagged(z, &heap), "#0=(#0#)");

        let v = heap.alloc_vector(vec![fx(1), fx(2)]);
        heap.vector_set(v, 1, v);
        let sym = heap.intern_symbol("z");
        let l = heap.list_from_iter([v, sym]);
        assert_eq!(format_tagged(l, &heap), "(#0=#(1 #0#) z)");
    }

    /// Only a cycle is labelled, as `write` labels (R7RS 6.13.3); structure
    /// that is merely shared prints in full each time.
    #[test]
    fn shared_structure_that_is_not_circular_is_printed_in_full() {
        let heap = Heap::new();
        let ys = heap.list_from_iter([fx(1), fx(2)]);
        let both = heap.list_from_iter([ys, ys]);
        assert_eq!(format_tagged(both, &heap), "((1 2) (1 2))");
    }

    /// The search walks a spine in a loop, as the printer does, so a long
    /// list costs it no stack.
    #[test]
    fn a_long_list_is_searched_without_recursing_on_its_spine() {
        let heap = Heap::new();
        let xs = heap.list_from_iter((0..200_000).map(fx));
        let printed = format_tagged(xs, &heap);
        assert!(printed.starts_with("(0 1 2 "), "{}", &printed[..20]);
        assert!(printed.ends_with(" 199999)"));
    }
}
