//! Track H/H2, families 36, 38, 39. Bounded sampling, not a proof.
//! Kernel: ordered tables of 0..12 masks over six scopes, binding forms' and
//! expansions' by turns (including empty sets, duplicates and bindings that do
//! not capture). Environments: 1..4 frames,
//! 0..6 insertions/frame (13..47 for the indexed property's, #613), nonempty
//! scope masks, optional plain `x`, both
//! name-visible and scope-only bindings, and values in 0..3 (deliberate ties).
//! Nonempty references exercise scoped resolution; plain access,
//! compiler/desugarer integration and GC are outside this domain.
//!
//! Frames are stored root first; insertions oldest first. Redefining an
//! identical scope set replaces its cell, retaining its insertion position.
//! The independent oracle uses bit arithmetic and binding identities.
//! Every write is checked against a snapshot of *all* generated bindings.
//! Replays use seed 284, 256 cases/property and at most 4096 shrink steps.
//!
//! There are no quarantines left. The file carried three — #289, #290 and
//! #291, the write path resolving per frame with its own copy of the rule —
//! each required to keep failing, plus a classifier that excused their input
//! shapes in the unrestricted property. All three are fixed; those tests are
//! ordinary regressions now and the unrestricted property requires every
//! generated case to hold.

use super::*;
use crate::heap::new_shared_heap;
use crate::scope::ScopeId;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestCaseError, TestRunner};

const SEED: u64 = 284;
const SENTINEL: i64 = 999;

fn runner() -> TestRunner {
    TestRunner::new(Config {
        cases: 256,
        max_shrink_iters: 4096,
        rng_seed: RngSeed::Fixed(SEED),
        // No machine-local seed files: failures print the minimized input,
        // and fixed seeds replay identically in the normal cargo test gate.
        failure_persistence: None,
        ..Config::default()
    })
}

fn check<S: Strategy>(strategy: S, test: impl Fn(S::Value) -> Result<(), TestCaseError>) {
    if let Err(error) = runner().run(&strategy, test) {
        panic!("H2 seed={SEED}, cases=256, shrink limit=4096: {error}");
    }
}

fn scopes(mask: u8) -> ScopeSet {
    let mut set = ScopeSet::new();
    for bit in 0..6 {
        if mask & (1 << bit) != 0 {
            set.add_scope(ScopeId(bit));
        }
    }
    set
}

/// The scopes that are expansions': the odd ones, as every `ScopeId`'s.
const EXPANSIONS: u8 = 0b10_1010;

/// The highest bit of a mask, which is the newest scope of its set.
fn newest(mask: u8) -> u8 {
    mask.checked_ilog2().map_or(0, |bit| 1 << bit)
}

// Independent specification, with no production scope helper: a mask captures
// the reference if it is empty, or if its highest bit is one of the
// reference's and the two agree in the expansions' bits below that one. The
// highest such bit wins, and of two masks with it the first.
fn oracle(reference: u8, masks: &[u8]) -> Option<usize> {
    let captures = |mask: u8| {
        let newest = newest(mask);
        let differ = (reference ^ mask) & EXPANSIONS;
        mask == 0 || (reference & newest != 0 && differ & (newest - 1) == 0)
    };
    let mut best: Option<usize> = None;
    for (i, &mask) in masks.iter().enumerate() {
        if captures(mask) && best.is_none_or(|best| newest(mask) > newest(masks[best])) {
            best = Some(i);
        }
    }
    best
}

/// The place, in an ordered table, of what a reference names; stopping where
/// the choice says that nothing further can win, or not.
fn named(reference: u8, masks: &[u8], stop: bool) -> Option<usize> {
    let reference = scopes(reference);
    let mut choice = Choice::new(&reference);
    for (i, &mask) in masks.iter().enumerate() {
        choice.show(&scopes(mask), || i);
        if stop && choice.is_settled() {
            break;
        }
    }
    choice.chosen()
}

#[test]
fn family39_ordered_tables_determinism_and_ties() {
    check(
        (0u8..64, prop::collection::vec(0u8..64, 0..13)),
        |(reference, masks)| {
            let expected = oracle(reference, &masks);
            for stop in [false, true] {
                prop_assert_eq!(named(reference, &masks, stop), expected);
            }
            Ok(())
        },
    );
}

#[test]
fn family39_chains_and_identical_scope_recency() {
    check(
        (0u8..64, prop::collection::vec(0u8..7, 0..13)),
        |(reference, levels)| {
            let masks: Vec<_> = levels.iter().map(|n| ((1u16 << n) - 1) as u8).collect();
            prop_assert_eq!(named(reference, &masks, false), oracle(reference, &masks));
            // A guaranteed tie on every case, even when the generated table is empty.
            prop_assert_eq!(named(reference, &[reference, reference], false), Some(0));
            Ok(())
        },
    );
}

#[derive(Clone, Debug)]
struct Frame {
    plain: Option<i64>,
    // (scope mask, value, name-visible). Nonempty scopes only.
    bindings: Vec<(u8, i64, bool)>,
}

fn frame() -> impl Strategy<Value = Frame> {
    frame_of(0..7)
}

/// A frame of `insertions` scoped bindings of `x`, before an identical set
/// replaces an earlier one's cell.
fn frame_of(insertions: std::ops::Range<usize>) -> impl Strategy<Value = Frame> {
    (
        prop::option::of(0i64..3),
        prop::collection::vec((1u8..64, 0i64..3, any::<bool>()), insertions),
    )
        .prop_map(|(plain, insertions)| {
            let mut bindings: Vec<(u8, i64, bool)> = Vec::new();
            for entry in insertions {
                if let Some(old) = bindings.iter_mut().find(|old| old.0 == entry.0) {
                    *old = entry;
                } else {
                    bindings.push(entry);
                }
            }
            Frame { plain, bindings }
        })
}

fn environments(heap: &SharedHeap, frames: &[Frame]) -> Vec<Rc<Environment>> {
    let mut envs = Vec::new();
    for frame in frames {
        // The root is a namespace, on the property's one heap: the only
        // coverage of a namespace's visible scoped writes.
        let env = Rc::new(match envs.last() {
            None => Environment::with_heap(heap),
            Some(parent) => Environment::child_frame(Rc::clone(parent)),
        });
        if let Some(value) = frame.plain {
            env.define(heap, "x", TaggedValue::fixnum(value));
        }
        for &(mask, value, visible) in &frame.bindings {
            if visible {
                env.define_scoped_definition(heap, "x", scopes(mask), TaggedValue::fixnum(value));
            } else {
                env.define_with_scopes(heap, "x", scopes(mask), TaggedValue::fixnum(value));
            }
        }
        // Unrelated names must never change either.
        env.define(heap, "untouched", TaggedValue::fixnum(17));
        envs.push(env);
    }
    envs
}

// A cell's identity is (frame index, scope mask); zero denotes plain `x`.
fn target(frames: &[Frame], reference: u8) -> Option<(usize, u8)> {
    let ordered: Vec<_> = frames
        .iter()
        .enumerate()
        .rev()
        .flat_map(|(i, f)| f.bindings.iter().rev().map(move |b| (i, b.0)))
        .collect();
    let masks: Vec<_> = ordered.iter().map(|(_, mask)| *mask).collect();
    if let Some(index) = oracle(reference, &masks) {
        return Some(ordered[index]);
    }
    let mut innermost = frames.iter().enumerate().rev();
    innermost
        .find(|(_, f)| f.plain.is_some())
        .map(|(i, _)| (i, 0))
}

fn snapshot(heap: &SharedHeap, envs: &[Rc<Environment>]) -> Vec<(usize, u8, i64)> {
    let mut result = Vec::new();
    for (i, env) in envs.iter().enumerate() {
        if let Some(value) = env.local_value(heap, "x") {
            result.push((i, 0, value.as_fixnum().unwrap()));
        }
        if let Some(bindings) = env.scoped_bindings.borrow().get("x") {
            for binding in bindings {
                let mask = binding.scopes.iter().fold(0, |m, s| m | (1 << s.0));
                let value = env.scoped_entry_value(heap, binding);
                result.push((i, mask, value.as_fixnum().unwrap()));
            }
        }
        assert_eq!(
            env.local_value(heap, "untouched")
                .and_then(|value| value.as_fixnum()),
            Some(17)
        );
    }
    result
}

fn read_matches(
    heap: &SharedHeap,
    frames: &[Frame],
    reference: u8,
    envs: &[Rc<Environment>],
) -> Result<(), TestCaseError> {
    let before = snapshot(heap, envs);
    let expected = target(frames, reference).map(|(i, mask)| {
        let mut cells = before.iter();
        cells.find(|cell| cell.0 == i && cell.1 == mask).unwrap().2
    });
    let innermost = envs.last().unwrap();
    let read = innermost
        .get_with_scopes(heap, "x", &scopes(reference))
        .map(|value| value.as_fixnum().unwrap());
    prop_assert_eq!(read, expected, "read disagrees with independent oracle");
    Ok(())
}

fn symmetry(heap: &SharedHeap, frames: &[Frame], reference: u8) -> Result<(), TestCaseError> {
    let envs = environments(heap, frames);
    read_matches(heap, frames, reference, &envs)?;
    let mut expected = snapshot(heap, &envs);
    let target = target(frames, reference);
    if let Some((i, mask)) = target {
        expected
            .iter_mut()
            .find(|c| c.0 == i && c.1 == mask)
            .unwrap()
            .2 = SENTINEL;
    }
    let written = envs.last().unwrap().set_with_scopes(
        heap,
        "x",
        &scopes(reference),
        TaggedValue::fixnum(SENTINEL),
    );
    let after = snapshot(heap, &envs);
    let should_write = target.is_some();
    if written.is_ok() != should_write || after != expected {
        let kind = match target {
            None => "H2-U unbound mutation",
            Some((_, 0)) => "H2-C plain fallback",
            Some(_) => "H2-B binding identity",
        };
        return Err(TestCaseError::fail(format!(
            "{kind}: target={target:?}, result={written:?}, expected={expected:?}, actual={after:?}"
        )));
    }
    if should_write {
        // The other cells may have started with equal values. Reading back
        // the unique sentinel proves that the read reaches this same cell.
        prop_assert_eq!(
            envs.last()
                .unwrap()
                .get_with_scopes(heap, "x", &scopes(reference)),
            Some(TaggedValue::fixnum(SENTINEL))
        );
    }
    Ok(())
}

/// #613: a root holding more scoped bindings of `x` than
/// `scope_index::INDEX_ABOVE` is resolved through the spelling's index, and
/// answers reads and writes as the oracle does. The root is a namespace (it
/// has no parent), so it is indexed past eight; the frames below it hold at
/// most 47 distinct sets, under `FRAME_INDEX_ABOVE`, and are scanned, long
/// ones included. Thirteen or more insertions over 63 sets usually leave
/// nine distinct ones or more; a root that does not is skipped.
#[test]
fn indexed_spellings_read_and_write_as_the_oracle_does() {
    let heap = new_shared_heap();
    check(
        (
            frame_of(13..48),
            prop::collection::vec(prop_oneof![frame(), frame_of(13..48)], 0..3),
            1u8..64,
        ),
        |(root, below, reference)| {
            prop_assume!(root.bindings.len() > crate::scope_index::INDEX_ABOVE);
            let frames: Vec<Frame> = std::iter::once(root).chain(below).collect();
            symmetry(&heap, &frames, reference)
        },
    );
}

#[test]
fn family36_39_arbitrary_environment_reads() {
    let heap = new_shared_heap();
    check(
        (prop::collection::vec(frame(), 1..5), 1u8..64),
        |(frames, reference)| {
            read_matches(&heap, &frames, reference, &environments(&heap, &frames))
        },
    );
}

#[test]
fn family38_nested_chain_binding_identity_with_equal_values() {
    let heap = new_shared_heap();
    // Runtime lexical nesting: scopes accumulate towards the leaf. Includes
    // empty frames, repeated scopes across frames, and unbound references.
    check(
        (
            prop::collection::vec(prop::collection::vec((1u8..7, 0i64..3), 0..7), 1..5),
            1u8..64,
        ),
        |(input, reference)| {
            let mut floor = 1;
            let frames: Vec<_> = input
                .into_iter()
                .map(|entries| {
                    let mut bindings = Vec::new();
                    for (level, value) in entries {
                        floor = floor.max(level);
                        let entry = (((1u16 << floor) - 1) as u8, value, false);
                        if let Some(old) = bindings
                            .last_mut()
                            .filter(|b: &&mut (u8, i64, bool)| b.0 == entry.0)
                        {
                            *old = entry;
                        } else {
                            bindings.push(entry);
                        }
                    }
                    Frame {
                        plain: None,
                        bindings,
                    }
                })
                .collect();
            symmetry(&heap, &frames, reference)
        },
    );
}

#[test]
fn family36_rejected_scoped_binding_is_not_plain_fallback() {
    let heap = new_shared_heap();
    check(
        (1u8..32, 0i64..3, any::<bool>(), 1usize..5),
        |(reference, value, plain, depth)| {
            // Bit 5 guarantees rejection even for name-visible scoped bindings.
            let mut frames = vec![Frame {
                plain: plain.then_some(value),
                bindings: vec![(32, value, true)],
            }];
            frames.extend((1..depth).map(|_| Frame {
                plain: None,
                bindings: vec![(reference | 32, value, true)],
            }));
            symmetry(&heap, &frames, reference)
        },
    );
}

/// #289, #1447: of two bindings that capture the reference, neither of whose
/// sets contains the other, the newer form's is written, and no other cell
/// moves. Refused as ambiguous until the rule was psyntax's.
///
/// Both arrangements: the pair in one frame, and split across two, since the
/// resolution is chain-wide and must see them the same way; and in either
/// order.
#[test]
fn h2_a_of_two_unordered_bindings_the_newer_is_written() {
    let heap = new_shared_heap();
    let frame = |bindings| Frame {
        plain: None,
        bindings,
    };
    check(
        (0i64..3, any::<bool>(), any::<bool>()),
        |(value, split, turned)| {
            let mut pair = [(0b1, value, false), (0b100, value, false)];
            if turned {
                pair.reverse();
            }
            let frames = if split {
                pair.map(|binding| frame(vec![binding])).to_vec()
            } else {
                vec![frame(pair.to_vec())]
            };
            prop_assert_eq!(target(&frames, 0b101).map(|cell| cell.1), Some(0b100));
            symmetry(&heap, &frames, 0b101)
        },
    );
}

/// #290: the newest binding wins wherever it sits. The write used to stop at
/// the first frame holding any candidate, so a child's older binding beat a
/// parent's newer one and the reference then read a cell it had not written.
#[test]
fn h2_b_a_newer_binding_in_a_parent_wins() {
    let heap = new_shared_heap();
    check(0i64..3, |value| {
        symmetry(
            &heap,
            &[
                Frame {
                    plain: None,
                    bindings: vec![(3, value, false)],
                },
                Frame {
                    plain: None,
                    bindings: vec![(1, value, false)],
                },
            ],
            3,
        )
    });
}

/// #291: with no eligible scoped binding the write falls back by name, and
/// the fallback starts where the resolution started. Starting at the root
/// left a plain binding in between readable and unwritable — and, with a
/// global of the same spelling, sent the assignment out of the frame.
#[test]
fn h2_c_the_fallback_reaches_a_non_root_plain_binding() {
    let heap = new_shared_heap();
    check((0i64..3, any::<bool>()), |(value, root_plain)| {
        symmetry(
            &heap,
            &[
                Frame {
                    plain: root_plain.then_some(value),
                    bindings: vec![],
                },
                Frame {
                    plain: Some(value),
                    bindings: vec![],
                },
            ],
            1,
        )
    });
}

/// The whole bounded domain, with nothing excused.
///
/// This carried three named quarantines — #289, #290 and #291 — and a
/// `known_defect` classifier that recognised their input shapes so a failure
/// on one counted as expected. All three are fixed, so the classifier is gone
/// and every generated case is simply required to hold: the read and the write
/// name the same binding, and an unbound reference writes nothing.
#[test]
fn family38_unrestricted_environment_symmetry() {
    let heap = new_shared_heap();
    check(
        (prop::collection::vec(frame(), 1..5), 1u8..64),
        |(frames, reference)| symmetry(&heap, &frames, reference),
    );
}
