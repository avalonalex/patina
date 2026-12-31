# Macro System Examples

This directory contains example files demonstrating the R7RS macro system implementation.

## Files

### `macros.scm`
Comprehensive examples showcasing various macro capabilities:
- **when** - Conditional macro (executes body when test is true)
- **unless** - Inverse conditional (executes body when test is false)  
- **swap!** - Variable swap demonstrating hygiene (prevents variable capture)
- **dup-first** - Simple list construction with pattern matching
- **test-and-double** - Conditional expression builder
- **list-twice** - Pattern matching with an ellipsis

### `macro_debug.scm`
Demonstrates the debug tracing system for macro expansion:
- How to turn macro expansion tracing on and off with `(macro-debug-mode 'on)` and `'off`
- Shows the `[MACRO]` debug output format
- Illustrates original form vs expanded form
- How to ask whether it is on, with `(macro-debug-mode 'status)`

## Usage

The examples are expressions whose values the REPL prints. From the repository's
root, give it a whole file:

```bash
cargo run --release --bin patina -- -i < crates/patina-tests/tests/fixtures/examples/macros.scm
```

or start it with `cargo run --release --bin patina` and paste them in one by one.

## Debug Tracing

To see how macros expand:

```scheme
;; Enable macro expansion tracing
(macro-debug-mode 'on)

;; Define and use a macro
(define-syntax when
  (syntax-rules ()
    ((when test body ...)
     (if test (begin body ...)))))

(when #t 42)
;; Among the lines it prints:
;; [MACRO] Expanding macro: when
;; [MACRO] Result: (if #t (begin 42))
;; 42
```

## How it works

[docs/MACRO_SYSTEM.md](../../../../../docs/MACRO_SYSTEM.md) describes the macro
system: how patterns are matched and templates filled, and how scope sets keep
expansion hygienic.
