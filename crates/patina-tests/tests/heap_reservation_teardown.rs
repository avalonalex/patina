//! Dropping an interpreter unmaps its heap's reservation of address space
//! (GC stage 5a.2, #1053): the range is gone from the process once the heap
//! is torn down, on both backends.
//!
//! One test in this binary, so that nothing else in the process maps while
//! it runs: a mapping made between the drop and the probe could take a freed
//! range, and the probe would see it as never given back.
//! `heap_teardown.rs` is not the place for the same reason: its tests run in
//! parallel. Unix only: the probe is `msync`.

#![cfg(unix)]

mod common;
use common::{tree_walker_interpreter, vm_interpreter};
use patina_core::heap::budget::MemoryLimits;
use patina_gc::reservation::live_reservations;
use patina_gc::vm::{page_is_mapped, page_size};
use std::ops::Range;

/// How many interpreters of each backend are made and dropped.
const EACH: usize = 64;

/// A program that allocates in the heap, so that the interpreter is torn
/// down with something in it.
const PROGRAM: &str = "(import (scheme base))
    (define (build n acc) (if (= n 0) acc (build (- n 1) (cons n acc))))
    (length (build 1000 '()))";

/// Whether the first and the last page of `range` are mapped, which the
/// probe answers alike for the two where the range is one mapping.
fn ends_mapped(range: &Range<usize>) -> (bool, bool) {
    let last = range.end - page_size();
    let probe = |page| page_is_mapped(page).expect("msync");
    (probe(range.start), probe(last))
}

/// The ranges `/proc/self/maps` lists that overlap `range`.
#[cfg(target_os = "linux")]
fn mappings_over(maps: &str, range: &Range<usize>) -> Vec<String> {
    maps.lines()
        .filter(|line| {
            let Some((start, end)) = line
                .split_whitespace()
                .next()
                .and_then(|r| r.split_once('-'))
            else {
                return false;
            };
            let parse = |hex| usize::from_str_radix(hex, 16).expect("a hex address");
            parse(start) < range.end && range.start < parse(end)
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_dropped_interpreter_unmaps_its_heap_s_reservation() {
    let expected = usize::try_from(MemoryLimits::detect().heap_reservation_bytes()).unwrap();
    let baseline = live_reservations();

    let mut vms = Vec::with_capacity(EACH);
    let mut walkers = Vec::with_capacity(EACH);
    for _ in 0..EACH {
        let vm = vm_interpreter();
        let walker = tree_walker_interpreter();
        let (value, _) = vm.eval_program_with_source_name_owned(PROGRAM, "teardown.scm");
        assert_eq!(vm.display_tagged(value.unwrap()), "1000", "vm");
        let (value, _) = walker.eval_program_with_source_name_owned(PROGRAM, "teardown.scm");
        assert_eq!(walker.display_tagged(value.unwrap()), "1000", "tree-walker");
        vms.push(vm);
        walkers.push(walker);
    }
    let probes: Vec<_> = (vms.iter().map(|interp| interp.heap_probe()))
        .chain(walkers.iter().map(|interp| interp.heap_probe()))
        .collect();
    let mut ranges: Vec<Range<usize>> = probes
        .iter()
        .map(|probe| probe.reservation_range().expect("a live heap"))
        .collect();

    // Each heap holds a reservation of its own, of the size the budget
    // asks, mapped from end to end: the probe's positive control.
    for range in &ranges {
        assert_eq!(range.len(), expected, "{range:x?}: halved");
        assert_eq!(
            ends_mapped(range),
            (true, true),
            "{range:x?}: a live heap's"
        );
    }
    ranges.sort_by_key(|range| range.start);
    for pair in ranges.windows(2) {
        assert!(
            pair[0].end <= pair[1].start,
            "{:x?} overlaps {:x?}",
            pair[0],
            pair[1]
        );
    }
    // A VM's machine reserves its register stack too: at least one
    // reservation each, and one more for each VM.
    assert!(
        live_reservations() >= baseline + 3 * EACH,
        "{}",
        live_reservations()
    );

    drop(vms);
    drop(walkers);

    assert!(
        probes.iter().all(|probe| probe.is_gone()),
        "a heap outlived its interpreter"
    );
    assert_eq!(
        live_reservations(),
        baseline,
        "every reservation was dropped"
    );
    for range in &ranges {
        assert_eq!(
            ends_mapped(range),
            (false, false),
            "{range:x?}: still mapped"
        );
    }
    #[cfg(target_os = "linux")]
    {
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        for range in &ranges {
            let over = mappings_over(&maps, range);
            assert!(over.is_empty(), "{range:x?}: {over:?}");
        }
    }
}
