#![allow(
    clippy::disallowed_methods,
    reason = "a benchmark host evaluates from outside, as an embedder does; the workspace's \
              re-entry rule (#622) is for the evaluator's own crates"
)]

//! The `many-heaps` probe of the GC benchmark set (#649): many interpreters
//! alive in one process, each with its own heap, as a test binary has them
//! (318 at most in one `patina-tests` process). It makes 300, runs a small
//! program in each and keeps them all, then prints how many it holds; the
//! benchmark mode reads the process's peak footprint. Stage 5's per-heap
//! reservations are judged by it ([K13]).
//!
//! Since 5a.2 (#1053) each heap reserves its address space when it is made,
//! and CI runs this on both legs: it fails where a heap got less than the
//! budget asks ([`MemoryLimits::heap_reservation_bytes`]) or the system
//! refused a size, which are K13's reservation failures, and it writes to
//! stderr how the placements went, which shows whether the system honoured
//! the hints at 2⁴⁰. Stdout stays the count, which the benchmark compares.
//!
//! [K13]: https://github.com/avalonalex/patina/blob/main/PRD/GC_PRD.md#k13

use patina_core::heap::budget::MemoryLimits;
use patina_gc::reservation::placement_stats;
use patina_interpreter::{VmInterpreter, format_interpreter_error};

fn main() {
    let count = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(300);
    let expected = usize::try_from(MemoryLimits::detect().heap_reservation_bytes())
        .expect("a 64-bit address space");
    let mut held = Vec::with_capacity(count);
    for i in 0..count {
        let interpreter = VmInterpreter::new_vm();
        let range = (interpreter.heap_probe().reservation_range()).expect("a live heap");
        assert_eq!(
            range.len(),
            expected,
            "heap {i}: a reservation of {range:x?}, short of the budget's"
        );
        let (result, sources) = interpreter.eval_program_with_source_name_owned(
            "(import (scheme base)) \
             (define (build n acc) (if (= n 0) acc (build (- n 1) (cons n acc)))) \
             (length (build 10000 '()))",
            "many-heaps.scm",
        );
        match result {
            Ok(value) => assert_eq!(interpreter.display_tagged(&value), "10000", "heap {i}"),
            Err(error) => panic!("{}", format_interpreter_error(&error, &sources.borrow())),
        }
        held.push(interpreter);
    }
    let stats = placement_stats();
    eprintln!(
        "many-heaps: {} heaps of {expected} bytes each; placed at the hint {}, elsewhere in the \
         window {}, unhinted {}; {} missed the window, {} sizes refused",
        held.len(),
        stats.placed_at_hint,
        stats.placed_hinted - stats.placed_at_hint,
        stats.placed_unhinted,
        stats.misses,
        stats.refused,
    );
    assert_eq!(stats.refused, 0, "a heap's reservation was refused a size");
    println!("{}", held.len());
}
