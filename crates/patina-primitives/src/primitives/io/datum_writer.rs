//! Datum Label Writer for handling circular and shared structures
//!
//! This module implements R7RS datum labels (#n= and #n#) for handling
//! circular and shared structures in output operations.
//!
//! The write path walks values through the context (#706): `write_tagged`
//! and `find_circular_tagged` for the compound types (pairs, vectors,
//! strings), and the leaf object types (BigInt, Symbol, etc.) by their kind
//! (`Cx::object_type`), each read through its own accessor: the writer is
//! lent no object (#1053). `format_write` and its siblings take the context. A host that
//! holds a word crosses it in first (`NoGcScope::cross`), as the interpreter's
//! `format_write_tagged` does.

use patina_core::debug_format::format_real;
use patina_core::{Cx, TaggedValue, Value};
use std::collections::{HashMap, HashSet};

/// Format a Real (f64) number in R7RS style (delegates to patina_core::debug_format::format_real)
fn format_real_number(f: f64, out: &mut String) {
    format_real(f, out);
}

/// Format a complex number from its real and imaginary parts.
///
/// R7RS rules:
/// - A zero part is omitted only when it is *exact*: `0+5i` → `+5i`, but
///   `0.0+5i` and `5.0+0.0i` keep the zero, because the short forms read
///   back with exact zero parts and so name different numbers
/// - Exact ±1 imaginary is displayed as `±i`: `3+1i` → `3+i`
/// - Inexact ±1.0 imaginary keeps the number: `3.0+1.0i` stays `3.0+1.0i`
fn format_complex<'gc>(cx: &Cx<'gc>, real_tv: Value<'gc>, imag_tv: Value<'gc>, out: &mut String) {
    // Helper: check if a part is exact 1 (not inexact 1.0)
    let is_exact_one = |tv: Value<'gc>| -> bool {
        if tv.is_fixnum() {
            return tv.as_fixnum_unchecked() == 1;
        }
        if let Some(n) = cx.get_bigint(tv) {
            use num_traits::One;
            return n == num_bigint::BigInt::one();
        }
        if let Some(r) = cx.get_rational(tv) {
            use num_traits::One;
            return r.is_one();
        }
        false
    };

    // Helper: check if a part is exact -1 (not inexact -1.0)
    let is_exact_neg_one = |tv: Value<'gc>| -> bool {
        if tv.is_fixnum() {
            return tv.as_fixnum_unchecked() == -1;
        }
        if let Some(n) = cx.get_bigint(tv) {
            use num_traits::One;
            return n == -num_bigint::BigInt::one();
        }
        if let Some(r) = cx.get_rational(tv) {
            use num_traits::One;
            return r == -num_rational::BigRational::one();
        }
        false
    };

    // Exact zeros may be dropped; inexact ones may not. `0.0+2.0i` is not
    // `+2.0i` and `1.0+0.0i` is not `1.0` — R7RS 6.2.6 has `(real? 3.0+0.0i)`
    // answer #f, so writing it as a real is writing a different number.
    let real_is_exact_zero = cx.is_exact_zero(real_tv);
    let imag_is_exact_zero = cx.is_exact_zero(imag_tv);

    if real_is_exact_zero && imag_is_exact_zero {
        out.push('0');
        return;
    }

    if imag_is_exact_zero {
        // Pure real
        format_tagged_leaf(cx, real_tv, out);
        return;
    }

    // A zero real part may be omitted only when it is *exact*: R7RS 7.1.1
    // reads a bare `<imaginary R>` as having an exact zero real part, so
    // `+2.0i` is a different number from `0.0+2.0i` and writing the second as
    // the first does not read back. `number->string` applies the same rule.
    if real_is_exact_zero {
        // Pure imaginary
        if is_exact_one(imag_tv) {
            out.push_str("+i");
        } else if is_exact_neg_one(imag_tv) {
            out.push_str("-i");
        } else {
            let mut imag_str = String::new();
            format_tagged_leaf(cx, imag_tv, &mut imag_str);
            if imag_str.starts_with('+') || imag_str.starts_with('-') {
                out.push_str(&imag_str);
            } else {
                out.push('+');
                out.push_str(&imag_str);
            }
            out.push('i');
        }
        return;
    }

    // Both parts non-zero
    format_tagged_leaf(cx, real_tv, out);

    if is_exact_one(imag_tv) {
        out.push_str("+i");
    } else if is_exact_neg_one(imag_tv) {
        out.push_str("-i");
    } else {
        let mut imag_str = String::new();
        format_tagged_leaf(cx, imag_tv, &mut imag_str);
        if imag_str.starts_with('+') || imag_str.starts_with('-') {
            out.push_str(&imag_str);
        } else {
            out.push('+');
            out.push_str(&imag_str);
        }
        out.push('i');
    }
}

/// Check if a symbol name needs vertical bar notation when written
///
/// Returns true if the symbol contains characters that require vertical bars
/// to be read back correctly (spaces, parentheses, starts with digit, etc.)
fn symbol_needs_vertical_bars(name: &str) -> bool {
    if name.is_empty() {
        return true;
    }

    let first_char = name.chars().next().unwrap();

    // Starts with digit -> looks like number
    if first_char.is_ascii_digit() {
        return true;
    }

    // `.digit` -> number (e.g. `.5`, `.5+3i`). The unsigned twin of the
    // `+/-.digit` case below, which was here without it: `(write (string->symbol
    // ".5"))` emitted `.5`, and reading that back gave the flonum 0.5 rather
    // than the symbol. A lone `.` is caught further down.
    if first_char == '.' && name.len() > 1 {
        let second_char = name.chars().nth(1).unwrap();
        if second_char.is_ascii_digit() {
            return true;
        }
    }

    // Check for +/- prefix (complex number or signed number)
    if (first_char == '+' || first_char == '-') && name.len() > 1 {
        let second_char = name.chars().nth(1).unwrap();

        if second_char.is_ascii_digit() {
            return true;
        }

        // +/-.digit -> number (e.g., -.4)
        if second_char == '.' && name.len() > 2 {
            let third_char = name.chars().nth(2).unwrap();
            if third_char.is_ascii_digit() {
                return true;
            }
        }

        // +i, -i, +I, -I -> imaginary number
        if matches!(second_char, 'i' | 'I') && name.len() == 2 {
            return true;
        }

        // Check for special floats or things that start with them (case insensitive)
        let lower = name.to_lowercase();
        if lower == "+inf.0"
            || lower == "-inf.0"
            || lower == "+nan.0"
            || lower == "-nan.0"
            || lower.starts_with("+inf.0")
            || lower.starts_with("-inf.0")
            || lower.starts_with("+nan.0")
            || lower.starts_with("-nan.0")
        {
            return true;
        }
    }

    // Single dot needs bars
    if name == "." {
        return true;
    }

    for (i, ch) in name.chars().enumerate() {
        if !ch.is_ascii() {
            return true;
        }

        if i == 0 {
            // Intentionally *stricter* than the lexer's `is_identifier_start`,
            // which also admits `@` and non-ASCII letters. This asks "would
            // every R7RS reader take this bare?", so it stays at 7.1.1 and
            // bar-quotes the rest — `@` writes as `|@|`, as Gauche does. Do
            // not sync the two lists; widening what we *read* must not narrow
            // what we escape.
            let is_valid_initial = ch.is_ascii_alphabetic()
                || matches!(
                    ch,
                    '!' | '$'
                        | '%'
                        | '&'
                        | '*'
                        | '/'
                        | ':'
                        | '<'
                        | '='
                        | '>'
                        | '?'
                        | '^'
                        | '_'
                        | '~'
                        | '+'
                        | '-'
                        | '.'
                );
            if !is_valid_initial {
                return true;
            }
        } else {
            let is_valid_subsequent = ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    '!' | '$'
                        | '%'
                        | '&'
                        | '*'
                        | '/'
                        | ':'
                        | '<'
                        | '='
                        | '>'
                        | '?'
                        | '^'
                        | '_'
                        | '~'
                        | '+'
                        | '-'
                        | '.'
                        | '@'
                );
            if !is_valid_subsequent {
                return true;
            }
        }
    }

    false
}

/// Escape special characters for display inside vertical bar notation.
/// R7RS requires that `|` and `\` be escaped as `\|` and `\\` respectively.
fn escape_for_vertical_bar(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    for ch in name.chars() {
        match ch {
            '|' => result.push_str("\\|"),
            '\\' => result.push_str("\\\\"),
            _ => result.push(ch),
        }
    }
    result
}

/// Write a symbol name, wrapping in vertical bars if needed (write mode only).
fn write_symbol_name(name: &str, display_mode: bool, out: &mut String) {
    if !display_mode && symbol_needs_vertical_bars(name) {
        out.push('|');
        out.push_str(&escape_for_vertical_bar(name));
        out.push('|');
    } else {
        out.push_str(name);
    }
}

/// The opening of an error object's printed form, shared by the three places
/// that write one.
///
/// A constant rather than a function, deliberately: the rest of the form is
/// the irritants and the closing `>`, and only a caller that can recurse into
/// a value can write those. A helper that emitted this much and left the `>`
/// to the caller would be an abstraction hiding half a delimiter pair.
const ERROR_OBJECT_OPEN: &str = "#<error-object: ";

/// Format a heap value that the datum writer treats as a leaf — one whose
/// parts, if any, it does not descend into.
///
/// Dispatches on the object's kind (`HeapObjectType`, which the heap answers
/// from an exhaustive match of its own) rather than probing accessors in
/// turn, so that a kind with no rendering here is a non-exhaustive `match`
/// at compile time instead of `#<unknown>` in a user's output. The match was
/// on the object itself, lent by the heap, until 5a.0.5 (#1053): a kind laid
/// out in a block has no enum to lend. It was
/// a probe chain until issue #181, and the chain had lost three kinds of value
/// an ordinary program can hold: an error object (`(guard (e (#t e)) (error
/// "boom"))`), a continuation, and — on the VM, where a `lambda` allocates
/// `VmClosure` rather than the tree-walker's `Procedure` — every user-defined
/// procedure. Two earlier misses were repaired by adding one more probe
/// (procedures in record fields, then environment specifiers), which is the
/// argument for dispatching instead.
///
/// This is not the only formatter over the heap's kinds:
/// `patina_core::debug_format` has its own match, and the two deliberately
/// differ — that one names things for a person debugging the interpreter
/// (`#<procedure:{code_id}>`, `#<macro:{name}>`, `#<delimited-continuation>`, a
/// cell's contents, a port's direction and source, an identifier's scope
/// set), where this one gives a Scheme program a stable answer that says
/// nothing about which backend produced the value. Adding a heap variant
/// means teaching both. Nothing here is `read`-able syntax; R7RS gives these
/// types no external representation.
fn format_leaf_object<'gc>(cx: &Cx<'gc>, tv: Value<'gc>, display_mode: bool, out: &mut String) {
    use patina_core::heap::HeapObjectType;
    use std::fmt::Write;

    // A closure has its own tag, so it never reaches the object dispatch.
    if tv.is_closure() {
        out.push_str("#<procedure>");
        return;
    }
    // Pairs, vectors and strings are tagged too, and every caller has already
    // handled them. Anything else non-object here has no rendering to give,
    // except a retired VM register's fill, which a debugging reader of the
    // registers may print (#625, GC_PRD §11.1); no program can hold one.
    if !tv.is_object() {
        out.push_str(if *tv == TaggedValue::DEAD_SLOT {
            "#<dead>"
        } else {
            "#<unknown>"
        });
        return;
    }

    match cx.object_type(tv) {
        HeapObjectType::Symbol => {
            let name = cx.get_symbol_name(tv).expect("a symbol");
            write_symbol_name(&name, display_mode, out)
        }
        // Its name's spelling, read through its symbol (#790).
        HeapObjectType::Identifier => {
            let name = cx
                .get_symbol_or_identifier_name(tv)
                .expect("an identifier's name is a symbol");
            write_symbol_name(&name, display_mode, out)
        }
        HeapObjectType::BigInt => out.push_str(&cx.get_bigint(tv).expect("a bignum").to_string()),
        HeapObjectType::Rational => {
            out.push_str(&cx.get_rational(tv).expect("a rational").to_string())
        }
        HeapObjectType::Real => format_real_number(cx.get_real(tv).expect("a flonum"), out),
        // The parts are values, so they are read as values.
        HeapObjectType::Complex => {
            let (real, imag) = cx.get_complex(tv).expect("a complex number");
            format_complex(cx, real, imag, out)
        }
        // Each byte by value: the writer holds no slice of the object.
        HeapObjectType::Bytevector => {
            out.push_str("#u8(");
            for i in 0..cx.bytevector_len(tv).expect("a bytevector") {
                if i > 0 {
                    out.push(' ');
                }
                let b = cx
                    .bytevector_u8_ref(tv, i)
                    .expect("an index below the length");
                out.push_str(&b.to_string());
            }
            out.push(')');
        }
        // Unreachable, and asserted rather than merely commented. This
        // function cannot render a nested value, so an error object's
        // irritants would be silently dropped here — which is the failure the
        // exhaustive match exists to prevent, arriving through a different
        // door. Both callers that can render them intercept the exception
        // first (`write_tagged`, `format_simple_recursive_tagged`), leaving
        // only `format_tagged_leaf`'s numeric path, where a complex number's
        // parts are never exceptions. A fourth caller must intercept it too;
        // the assertion is how that is found in a debug build, and the lossy
        // rendering below is what a release build degrades to rather than
        // panicking inside a formatter.
        HeapObjectType::Exception => {
            debug_assert!(
                false,
                "an error object reached the leaf formatter, which cannot \
                 render its irritants: intercept it in the caller"
            );
            out.push_str(ERROR_OBJECT_OPEN);
            if let Some((_kind, message, _irritants)) = cx.get_exception(tv) {
                out.push_str(&message);
            }
            out.push('>');
        }
        // Every kind of procedure prints alike, so the two backends agree:
        // `Procedure` is both backends' primitives, `Closure` a `lambda` the
        // tree-walker made (#990). One the VM compiled has its own tag and
        // was written above; `VmClosure` is reserved since 5c.4 (#1055).
        HeapObjectType::Procedure | HeapObjectType::Closure | HeapObjectType::VmClosure => {
            out.push_str("#<procedure>")
        }
        HeapObjectType::Port => out.push_str("#<port>"),
        // A VM code descriptor, which a program never holds (#942).
        HeapObjectType::VmCode => out.push_str("#<code>"),
        HeapObjectType::RecordType => {
            let name = cx.record_type_spelling(tv);
            write!(out, "#<record-type {}>", name.as_deref().unwrap_or("")).unwrap()
        }
        // Its type's name, read through the type's object (4g.4, #1022).
        HeapObjectType::Record => {
            let name = cx
                .record_type_of(tv)
                .and_then(|t| cx.record_type_spelling(t).map(|n| n.to_string()));
            write!(out, "#<record {}>", name.as_deref().unwrap_or("")).unwrap()
        }
        // Opaque, see the doc of the heap's `Ephemeron` variant.
        HeapObjectType::Ephemeron => out.push_str("#<ephemeron>"),
        HeapObjectType::Promise => out.push_str("#<promise>"),
        HeapObjectType::Macro => out.push_str("#<macro>"),
        // Syntactic keyword. Not dead, though it is hard to reach: a variable
        // reference to syntax is refused at desugar time, so this formats the
        // residual cases pinned in `patina-tests/tests/syntax_as_a_value.rs`
        // (a forward reference, a shadowed spelling). Names the form rather
        // than the binding it arrived through, so `blk` still writes
        // `#<syntax:begin>`.
        HeapObjectType::CoreSyntax => {
            let form = cx.get_core_syntax(tv).expect("a syntactic keyword");
            write!(out, "#<syntax:{}>", form).unwrap()
        }
        HeapObjectType::Values => out.push_str("#<values>"),
        // A procedure per R7RS §4.2.6, named for what it is.
        HeapObjectType::Parameter => out.push_str("#<parameter>"),
        HeapObjectType::Environment => out.push_str("#<environment>"),
        // One spelling for all three: the tree-walker captures into
        // `Continuation`, the VM into an object of words of its own, and a
        // program cannot tell which backend it is running on.
        HeapObjectType::Continuation
        | HeapObjectType::VmContinuation
        | HeapObjectType::VmDelimitedContinuation => out.push_str("#<continuation>"),
        HeapObjectType::PromptTag => out.push_str(&cx.prompt_tag_text(tv).unwrap_or_default()),
        // The rest are internal and should reach no program's output — a
        // freed slot is a use-after-free that the heap's readers refuse in a check
        // build, so that arm only renders in a plain release one. They are
        // spelled out anyway, because the point of the match is that the next
        // variant added cannot quietly become `#<unknown>`.
        HeapObjectType::MutableCell => out.push_str("#<cell>"),
        HeapObjectType::PromiseBox => out.push_str("#<promise-box>"),
        HeapObjectType::GlobalCell => out.push_str("#<binding-cell>"),
        HeapObjectType::BindingRecord => out.push_str("#<binding-record>"),
        HeapObjectType::LabelPlaceholder => {
            let n = cx.label_placeholder(tv).expect("a label placeholder");
            write!(out, "#<label-placeholder:{}>", n).unwrap()
        }
        HeapObjectType::Free => out.push_str("#<gc-freed-slot>"),
        // Reserved: no object has this type (#930).
        HeapObjectType::Library => out.push_str("#<unknown>"),
    }
}

/// Format a value as a leaf (non-compound) for numeric display.
/// Handles inline types and delegates to format_leaf_object for TAG_OBJECT.
/// Used internally by format_complex — always uses write mode for numbers.
fn format_tagged_leaf<'gc>(cx: &Cx<'gc>, tv: Value<'gc>, out: &mut String) {
    if tv.is_fixnum() {
        out.push_str(&tv.as_fixnum_unchecked().to_string());
    } else if tv.is_boolean() {
        out.push_str(if tv.as_bool_unchecked() { "#t" } else { "#f" });
    } else if tv.is_null() {
        out.push_str("()");
    } else if tv.is_char() {
        out.push_str(&tv.to_string());
    } else if tv.is_eof() {
        out.push_str("#<eof>");
    } else if tv == Value::UNSPECIFIED {
        out.push_str("#<unspecified>");
    } else {
        format_leaf_object(cx, tv, false, out);
    }
}

/// What pass 1 found at an address it reached.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Entry {
    /// Not seen before — descend into it.
    Fresh,
    /// On the path from the root to here: reaching it again closes a cycle.
    OnPath,
    /// Fully walked already, from somewhere else: shared, not circular.
    Seen,
}

/// Writer that handles circular/shared structures using datum labels
pub(super) struct DatumLabelWriter<'a, 'gc> {
    /// Maps pointer addresses to label numbers for circular structures
    labels: HashMap<usize, usize>,
    /// Set of addresses currently on the traversal stack (for detecting cycles)
    on_stack: HashMap<usize, bool>,
    /// Scratch for pass 1's iterative walk down a cons chain. A field so that
    /// walking many short lists costs one allocation, not one per list.
    spine: Vec<usize>,
    /// Next label number to assign
    next_label: usize,
    /// Whether we're in display mode (strings without quotes, chars without #\)
    display_mode: bool,
    /// Whether to label all shared structures (write-shared) or only circular (write)
    label_shared: bool,
    /// The context the values are read through
    cx: &'a Cx<'gc>,
}

impl<'a, 'gc> DatumLabelWriter<'a, 'gc> {
    pub(super) fn new(display_mode: bool, label_shared: bool, cx: &'a Cx<'gc>) -> Self {
        Self {
            labels: HashMap::new(),
            on_stack: HashMap::new(),
            spine: Vec::new(),
            next_label: 0,
            display_mode,
            label_shared,
            cx,
        }
    }

    // =========================================================================
    // Pass 1: Find circular (and optionally shared) structures
    // =========================================================================

    /// What pass 1 found when it reached an address.
    fn enter(&mut self, addr: usize) -> Entry {
        // One lookup for a three-way answer. The two-lookup form this
        // replaces (`get(..) == Some(true)` then `contains_key`) had to be
        // spelled out per branch, and one branch was written with only half
        // of it — see `Entry::OnPath`.
        match self.on_stack.get(&addr) {
            Some(true) => Entry::OnPath,
            Some(false) => Entry::Seen,
            None => {
                self.on_stack.insert(addr, true);
                Entry::Fresh
            }
        }
    }

    /// Give `addr` a label if it has none.
    fn assign_label(&mut self, addr: usize) {
        if !self.labels.contains_key(&addr) {
            self.labels.insert(addr, self.next_label);
            self.next_label += 1;
        }
    }

    /// Decide `addr` and report whether the caller should descend into it.
    ///
    /// The whole labelling rule, in one place for every kind of value the
    /// writer descends into. It was open-coded per branch, and the error
    /// object's copy was missing the `OnPath` arm — so a cycle running
    /// through an irritant got no label and pass 2 recursed until the process
    /// aborted. Three copies of a rule are three chances to write two of it.
    fn visit(&mut self, addr: usize) -> bool {
        match self.enter(addr) {
            // Reached itself: a cycle, which must be labelled whichever
            // procedure is writing — `write` labels exactly these.
            Entry::OnPath => {
                self.assign_label(addr);
                false
            }
            // Reached again, but not from within itself: shared, not
            // circular. Only `write-shared` labels these.
            Entry::Seen => {
                if self.label_shared {
                    self.assign_label(addr);
                }
                false
            }
            Entry::Fresh => true,
        }
    }

    /// Find circular structures starting from a value (primary path).
    /// Only recurses into compound types (pairs, vectors, error objects).
    /// Immediate types, strings, and closures have no sub-structure.
    pub(super) fn find_circular_tagged(&mut self, tv: Value<'gc>) {
        if tv.is_pair() {
            // The cdr chain is walked, not recursed into. A list's spine is
            // length, not nesting, and spending a frame per element on it is
            // what made `(write <100_000-element list>)` abort the process —
            // a stack overflow, which is not a Scheme error and which no
            // `guard` can catch. Only the cars recurse.
            //
            // Every pair of the spine stays on `on_stack` until the walk
            // ends, which is what the recursion's unwind did; the addresses
            // are cleared together at the end. `spine` is a field rather than
            // a local so that a datum full of small lists does not allocate
            // once per list.
            let base = self.spine.len();
            let mut current = tv;
            loop {
                let addr = current.raw() as usize;
                if !self.visit(addr) {
                    break;
                }
                self.spine.push(addr);

                let (car_tv, cdr_tv) = self.cx.get_pair(current);
                self.find_circular_tagged(car_tv);
                if !cdr_tv.is_pair() {
                    self.find_circular_tagged(cdr_tv);
                    break;
                }
                current = cdr_tv;
            }
            for i in base..self.spine.len() {
                self.on_stack.insert(self.spine[i], false);
            }
            self.spine.truncate(base);
        } else if tv.is_vector() {
            let addr = tv.raw() as usize;
            if !self.visit(addr) {
                return;
            }
            let elements: Vec<Value<'gc>> = self.cx.vector_slice(tv).to_vec();
            for elem_tv in &elements {
                self.find_circular_tagged(*elem_tv);
            }
            self.on_stack.insert(addr, false);
        } else if tv.is_object() && self.is_exception(tv) {
            // An error object's irritants are ordinary values that the writer
            // prints, so it is labelled on the same terms as the pair and the
            // vector above: the rule is about what the writer descends into.
            //
            // Including cycles. An earlier comment here reasoned that an
            // exception could not be part of one, because `alloc_exception`
            // takes its irritants by value and nothing mutates them
            // afterwards. That is true of the `Vec` and false of the values
            // in it — an irritant is an ordinary mutable pair:
            //
            //   (define xs (list 1))
            //   (define e (guard (c (#t c)) (error "boom" xs)))
            //   (set-car! xs e)          ; e -> xs -> e
            //
            // which aborted the process on `(write e)`, `(display e)` and on
            // reporting `(raise e)`.
            let addr = tv.raw() as usize;
            if !self.visit(addr) {
                return;
            }
            let irritants = self
                .cx
                .get_exception(tv)
                .map(|(_, _, irritants)| irritants)
                .unwrap_or_default();
            for irritant in irritants {
                self.find_circular_tagged(irritant);
            }
            self.on_stack.insert(addr, false);
        }
        // Immediate types, strings, closures, other objects: no compound structure to traverse
    }

    // =========================================================================
    // Pass 2: Write with labels
    // =========================================================================

    /// Write a value with datum labels (primary path).
    /// Handles immediate types and native heap types directly.
    pub(super) fn write_tagged(
        &self,
        tv: Value<'gc>,
        out: &mut String,
        emitted: &mut HashSet<usize>,
    ) {
        // Immediate types — format directly
        if tv.is_fixnum() {
            out.push_str(&tv.as_fixnum_unchecked().to_string());
            return;
        }
        if tv.is_null() {
            out.push_str("()");
            return;
        }
        if tv.is_boolean() {
            out.push_str(if tv.as_bool_unchecked() { "#t" } else { "#f" });
            return;
        }
        if tv.is_char() {
            let c = tv.as_char_unchecked();
            if self.display_mode {
                out.push(c);
            } else {
                // TaggedValue::Display handles named chars (#\space, #\newline, etc.)
                out.push_str(&tv.to_string());
            }
            return;
        }
        if tv.is_eof() {
            out.push_str("#<eof>");
            return;
        }
        if tv == Value::UNSPECIFIED {
            out.push_str("#<unspecified>");
            return;
        }

        // Native heap pair
        if tv.is_pair() {
            if self.emit_label(tv, out, emitted) {
                return;
            }

            if self.write_quote_shorthand_tagged(tv, out, emitted) {
                return;
            }

            out.push('(');
            self.write_tagged_list_contents(tv, out, emitted);
            out.push(')');
            return;
        }

        // Native heap vector
        if tv.is_vector() {
            if self.emit_label(tv, out, emitted) {
                return;
            }

            let elements: Vec<Value<'gc>> = self.cx.vector_slice(tv).to_vec();
            out.push_str("#(");
            for (i, elem_tv) in elements.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                self.write_tagged(*elem_tv, out, emitted);
            }
            out.push(')');
            return;
        }

        // Native heap string
        if tv.is_string() {
            let chars = self.cx.get_string_chars(tv);
            if self.display_mode {
                for &c in chars.iter() {
                    out.push(c);
                }
            } else {
                out.push('"');
                for &c in chars.iter() {
                    match c {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        '\t' => out.push_str("\\t"),
                        c if c.is_control() => {
                            out.push_str(&format!("\\x{:02x};", c as u32));
                        }
                        c => out.push(c),
                    }
                }
                out.push('"');
            }
            return;
        }

        // An error object is the one "leaf" holding values the writer prints.
        // It is rendered here rather than in `format_leaf_object` because only
        // this function can render them properly: the irritants get the
        // ambient display/write mode and the datum labels, the same treatment
        // a vector's elements get.
        // `is_exception` first, and `emit_label` before the contents are
        // extracted: a back-reference writes `#n#` and nothing else, so a
        // second occurrence must not pay to copy a message and irritants it
        // will throw away.
        if self.is_exception(tv) {
            if self.emit_label(tv, out, emitted) {
                return;
            }
            let (message, irritants) = self
                .cx
                .get_exception(tv)
                .map(|(_, message, irritants)| (message, irritants))
                .expect("is_exception just said so");
            out.push_str(ERROR_OBJECT_OPEN);
            out.push_str(&message);
            for irritant in irritants {
                out.push(' ');
                self.write_tagged(irritant, out, emitted);
            }
            out.push('>');
            return;
        }

        // Leaf kinds: format by the object's type, through its accessors
        format_leaf_object(self.cx, tv, self.display_mode, out);
    }

    /// Write whatever label `tv` carries, and say whether that finished the
    /// job: `true` means a back-reference `#n#` was written and the caller
    /// must write nothing more, `false` means the caller writes the value
    /// (behind a `#n=` if this wrote one, or bare if there is no label).
    ///
    /// The one place either form of a label is written. Every kind of value
    /// the writer descends into needs the same three lines, and a fourth copy
    /// of them is how the rule drifts.
    fn emit_label(&self, tv: Value<'gc>, out: &mut String, emitted: &mut HashSet<usize>) -> bool {
        use std::fmt::Write;
        let addr = tv.raw() as usize;
        let Some(&label) = self.labels.get(&addr) else {
            return false;
        };
        if emitted.insert(addr) {
            write!(out, "#{}=", label).unwrap();
            false
        } else {
            write!(out, "#{}#", label).unwrap();
            true
        }
    }

    /// Whether `tv` carries a datum label — the question both elision sites
    /// have to ask.
    ///
    /// **A pair the writer elides must not carry a label.** A label can only
    /// be written where the pair it names is written, so eliding a labelled
    /// pair either loses the sharing it records or strands a `#n#` whose
    /// definition never appears. The two elisions are the quote shorthand's
    /// cdr and the list notation's inlined tail, and both consult this.
    fn is_labelled(&self, tv: Value<'gc>) -> bool {
        self.labels.contains_key(&(tv.raw() as usize))
    }

    /// Whether `tv` is an error object, without extracting anything from it.
    ///
    /// Pass 1 asks this of every object-tagged leaf it meets — every symbol,
    /// bignum, flonum, record, port and procedure in the datum — so it must
    /// not allocate. Copying the irritants unconditionally made the common
    /// answer (`no`) pay for a `Vec`.
    fn is_exception(&self, tv: Value<'gc>) -> bool {
        self.cx.is_exception(tv)
    }

    /// Write list contents from a native heap pair.
    fn write_tagged_list_contents(
        &self,
        tv: Value<'gc>,
        out: &mut String,
        emitted: &mut HashSet<usize>,
    ) {
        // The spine is walked, not recursed into: no tail costs a frame, so
        // depth is the datum's nesting and never its length. `write` on a
        // 100_000-element list used to abort the process, and a stack
        // overflow is not a Scheme error — no `guard` can catch it.
        //
        // A *labelled* tail leaves the list notation, because a label has to
        // be written where the pair it names is written: `(1 . #0=(2 3 .
        // #0#))`. That opens a paren, so it looks like it has to recurse —
        // but the paren only has to be *closed* eventually, not closed by a
        // returning call. Counting the ones still open and emitting them at
        // the end keeps a fully shared spine flat too, which is what
        // `write-shared` produces from a list consed with all of its tails.
        let mut deferred_closes = 0usize;
        let mut current = tv;
        loop {
            let (car_tv, cdr_tv) = self.cx.get_pair(current);

            self.write_tagged(car_tv, out, emitted);

            // End of a proper list.
            if cdr_tv.is_null() {
                break;
            }

            // An improper tail is written as itself, after a dot.
            if !cdr_tv.is_pair() {
                out.push_str(" . ");
                self.write_tagged(cdr_tv, out, emitted);
                break;
            }

            // An unlabelled tail continues the list inline — the common case,
            // and the one that must not nest.
            if !self.is_labelled(cdr_tv) {
                out.push(' ');
                current = cdr_tv;
                continue;
            }

            out.push_str(" . ");
            // Already written once: a back-reference finishes the datum.
            if self.emit_label(cdr_tv, out, emitted) {
                break;
            }
            // `#n='x` is self-contained, so there is no paren to defer.
            if self.write_quote_shorthand_tagged(cdr_tv, out, emitted) {
                break;
            }
            out.push('(');
            deferred_closes += 1;
            current = cdr_tv;
        }

        for _ in 0..deferred_closes {
            out.push(')');
        }
    }

    /// Write `(quote x)` as `'x`, and the same for the other three prefixes,
    /// reporting whether it applied. Nothing is written unless it does.
    ///
    /// Writes into the caller's `emitted` set: the shorthand is part of the
    /// enclosing datum, so it has to know which labels that datum has already
    /// defined. Rendering it separately defines one label twice (issue #188).
    ///
    /// Runs for every pair the writer meets, so the cheap disqualifier — the
    /// car is not one of four symbols — is tested before anything else is
    /// read.
    fn write_quote_shorthand_tagged(
        &self,
        tv: Value<'gc>,
        out: &mut String,
        emitted: &mut HashSet<usize>,
    ) -> bool {
        let prefix = match self
            .cx
            .get_symbol_or_identifier_name(self.cx.car(tv))
            .as_deref()
        {
            Some("quote") => Some("'"),
            Some("quasiquote") => Some("`"),
            Some("unquote") => Some(","),
            Some("unquote-splicing") => Some(",@"),
            _ => None,
        };
        let Some(prefix) = prefix else {
            return false;
        };

        // The cdr must be a single-element list: a pair, with a null cdr...
        let cdr_tv = self.cx.cdr(tv);
        if !cdr_tv.is_pair() {
            return false;
        }

        // ...and carrying no label, because `'x` writes no pair for it and a
        // label has to be written where its pair is. Declining sends the datum
        // through the list notation, which has somewhere to put it:
        // `(quote . #0=((1)))`, which is what chibi and Gauche both answer.
        if self.is_labelled(cdr_tv) {
            return false;
        }

        let (inner_car, inner_cdr) = self.cx.get_pair(cdr_tv);
        if !inner_cdr.is_null() {
            return false;
        }

        out.push_str(prefix);
        self.write_tagged(inner_car, out, emitted);
        true
    }
}

// =============================================================================
// Public entry points
// =============================================================================

/// Format a value for write (machine-readable, datum labels for circular only)
pub fn format_write<'gc>(cx: &Cx<'gc>, v: Value<'gc>) -> String {
    format_labelled(cx, v, false, false)
}

/// Format a value for display (human-readable, datum labels for circular only)
pub fn format_display<'gc>(cx: &Cx<'gc>, v: Value<'gc>) -> String {
    format_labelled(cx, v, true, false)
}

/// Format a value for write-shared (datum labels for all shared)
pub(super) fn format_write_shared<'gc>(cx: &Cx<'gc>, v: Value<'gc>) -> String {
    format_labelled(cx, v, false, true)
}

/// Format a value for write-simple (no datum labels)
pub(super) fn format_write_simple<'gc>(cx: &Cx<'gc>, v: Value<'gc>) -> String {
    format_simple_recursive_tagged(cx, v, false)
}

/// The writers on a word, for this module's tests, which hold words: each
/// crosses its word in first, as a host does (`NoGcScope::cross`).
#[cfg(test)]
fn format_write_tagged(tv: TaggedValue, heap: &patina_core::SharedHeap) -> String {
    patina_core::NoGcScope::cross(heap, [tv], |cx, [v]| format_write(cx, v))
}

#[cfg(test)]
fn format_write_shared_tagged(tv: TaggedValue, heap: &patina_core::SharedHeap) -> String {
    patina_core::NoGcScope::cross(heap, [tv], |cx, [v]| format_write_shared(cx, v))
}

#[cfg(test)]
fn format_write_simple_tagged(tv: TaggedValue, heap: &patina_core::SharedHeap) -> String {
    patina_core::NoGcScope::cross(heap, [tv], |cx, [v]| format_write_simple(cx, v))
}

/// The two passes of a labelled write: find the labels, then write.
fn format_labelled<'gc>(
    cx: &Cx<'gc>,
    v: Value<'gc>,
    display_mode: bool,
    label_shared: bool,
) -> String {
    let mut writer = DatumLabelWriter::new(display_mode, label_shared, cx);
    writer.find_circular_tagged(v);

    let mut output = String::new();
    let mut emitted = HashSet::new();
    writer.write_tagged(v, &mut output, &mut emitted);
    output
}

// =============================================================================
// Simple recursive formatting (no circular structure handling)
// =============================================================================

/// Format a value without circular structure handling (primary path).
/// Handles immediate types and native heap types directly.
fn format_simple_recursive_tagged<'gc>(cx: &Cx<'gc>, tv: Value<'gc>, display: bool) -> String {
    // Immediate types
    if tv.is_fixnum() {
        return tv.as_fixnum_unchecked().to_string();
    }
    if tv.is_null() {
        return "()".to_string();
    }
    if tv.is_boolean() {
        return if tv.as_bool_unchecked() { "#t" } else { "#f" }.to_string();
    }
    if tv.is_char() {
        if display {
            return tv.as_char_unchecked().to_string();
        }
        // TaggedValue::Display handles named chars (#\space, #\newline, etc.)
        return tv.to_string();
    }
    if tv.is_eof() {
        return "#<eof>".to_string();
    }
    if tv == Value::UNSPECIFIED {
        return "#<unspecified>".to_string();
    }

    // Native heap pair
    if tv.is_pair() {
        let (car_tv, cdr_tv) = cx.get_pair(tv);
        let mut result = String::from("(");
        result.push_str(&format_simple_recursive_tagged(cx, car_tv, display));
        format_simple_list_tail(cx, cdr_tv, &mut result, display);
        result.push(')');
        return result;
    }

    // Native heap vector
    if tv.is_vector() {
        let elements: Vec<Value<'gc>> = cx.vector_slice(tv).to_vec();
        let mut result = String::from("#(");
        for (i, elem_tv) in elements.iter().enumerate() {
            if i > 0 {
                result.push(' ');
            }
            result.push_str(&format_simple_recursive_tagged(cx, *elem_tv, display));
        }
        result.push(')');
        return result;
    }

    // Native heap string
    if tv.is_string() {
        let chars = cx.get_string_chars(tv);
        if display {
            return chars.iter().collect();
        }
        let mut result = String::from("\"");
        for &c in chars.iter() {
            match c {
                '"' => result.push_str("\\\""),
                '\\' => result.push_str("\\\\"),
                '\n' => result.push_str("\\n"),
                '\r' => result.push_str("\\r"),
                '\t' => result.push_str("\\t"),
                c if c.is_control() => {
                    result.push_str(&format!("\\x{:02x};", c as u32));
                }
                c => result.push(c),
            }
        }
        result.push('"');
        return result;
    }

    // Leaf kinds
    // See `write_tagged` for why the error object is rendered here. This is
    // `write-simple`'s path, so its irritants get no datum labels — R7RS
    // §6.13.3 lets `write-simple` diverge on a cycle, and a circular irritant
    // is a cycle like any other.
    if let Some((_, message, irritants)) = cx.get_exception(tv) {
        let mut result = String::from(ERROR_OBJECT_OPEN);
        result.push_str(&message);
        for irritant in irritants {
            result.push(' ');
            result.push_str(&format_simple_recursive_tagged(cx, irritant, display));
        }
        result.push('>');
        return result;
    }
    let mut result = String::new();
    format_leaf_object(cx, tv, display, &mut result);
    result
}

/// Format remaining list elements (cdr chain) in simple mode.
fn format_simple_list_tail<'gc>(
    cx: &Cx<'gc>,
    start: Value<'gc>,
    result: &mut String,
    display: bool,
) {
    let mut cdr_tv = start;
    loop {
        if cdr_tv.is_null() {
            break;
        } else if cdr_tv.is_pair() {
            let (car, next) = cx.get_pair(cdr_tv);
            result.push(' ');
            result.push_str(&format_simple_recursive_tagged(cx, car, display));
            cdr_tv = next;
        } else {
            // Non-pair, non-null — dotted pair
            result.push_str(" . ");
            result.push_str(&format_simple_recursive_tagged(cx, cdr_tv, display));
            break;
        }
    }
}

#[cfg(test)]
#[path = "datum_writer_properties.rs"]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;
    use patina_frontend::Parser;
    use proptest::prelude::*;

    // Arbitrary Unicode exercises escaping; ASCII names and number-like
    // prefixes exercise the narrower set the writer actually leaves bare.
    pub(super) fn symbol_names() -> impl Strategy<Value = String> {
        prop_oneof![
            proptest::collection::vec(any::<char>(), 0..80)
                .prop_map(|chars| chars.into_iter().collect()),
            "[a-zA-Z0-9!$%&*/:<=>?^_~+@.-]{0,80}",
            (
                prop::sample::select(vec!["+i", "-i", "+I", "-I", "+nan.0", "-inf.0"]),
                "[a-zA-Z0-9+@./_-]{0,40}",
            )
                .prop_map(|(prefix, suffix)| format!("{prefix}{suffix}")),
        ]
    }

    fn assert_symbol_round_trip(name: &str) {
        let heap = patina_core::new_shared_heap();
        let symbol = heap.borrow_mut().intern_symbol(name);
        for writer in [
            format_write_tagged,
            format_write_simple_tagged,
            format_write_shared_tagged,
        ] {
            let text = writer(symbol, &heap);
            let mut parser = Parser::new(&text).unwrap();
            patina_core::NoGcScope::with_cx(&heap, |cx| {
                let value = parser.parse_next(cx).unwrap_or_else(|e| {
                    panic!("symbol {name:?} written as {text:?} failed to read: {e}")
                });
                assert_eq!(
                    value.map(|v| v.tagged()),
                    Some(symbol),
                    "symbol {name:?} written as {text:?}"
                );
                assert_eq!(
                    parser.parse_next(cx).unwrap(),
                    None,
                    "extra datum in {text:?}"
                );
            });
        }
    }

    #[test]
    fn numeric_looking_symbols_round_trip() {
        for name in [
            "",
            "+inf",
            "+id",
            "-in",
            "+nan.0abc",
            "+INF",
            "+i",
            "-i",
            "+inf.0",
            "+inf.0i",
            "+nan.0",
            ".5",
            "@",
            "a|b",
            "a\\b",
            "a\0b",
            "λ",
        ] {
            assert_symbol_round_trip(name);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 1024, ..super::properties::config() })]

        #[test]
        fn every_written_symbol_reads_back(name in symbol_names()) {
            assert_symbol_round_trip(&name);
        }
    }
}
