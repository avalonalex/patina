//! What a walk of two structures has already entered, so that `equal?` ends
//! on circular ones ([`Heap::tagged_values_equal`]) and ends soon (#1323).
//!
//! To record every pair of objects costs far more than the walk itself, and a
//! structure without cycles gains nothing by it. So the walk takes turns: a
//! long stretch that records nothing, then a short one that records, each
//! twice as long as the one of its kind before. This is the interleaving of
//! M. D. Adams and R. K. Dybvig, "Efficient Nondestructive Equality Checking
//! for Trees and Graphs" (ICFP 2008), but with stretches that grow, so that
//! what recording costs stays a small share of a long walk.
//!
//! **Right.** To be entered twice is to be compared already, or in the middle
//! of it: whatever difference there is, the first visit finds. So it is right
//! to pass over a pair seen before, and right to miss one that was. Objects
//! are kept in classes rather than pairs: once `a` was entered with `b` and
//! `b` with `c`, `a` with `c` is passed over, since `equal?` is transitive.
//!
//! **Ends.** Each pair that is new to a recording stretch makes two classes
//! one, which can happen fewer times than there are objects. So the first
//! recording stretch with room for as many new pairs as the two structures
//! have objects is the last: in it, everything else is passed over.
//!
//! **Stays small.** What a stretch without recording enters twice, the walk
//! can put on its worklist twice. So once a walk is long already and its
//! worklist too, everything is recorded from there on, and the worklist grows
//! by no more than the objects that are left. Lists and trees, whose
//! worklists are short, go on in turns.
//!
//! [`Heap::tagged_values_equal`]: super::Heap::tagged_values_equal

use crate::tagged_value::TaggedValue;
use rustc_hash::FxHashMap;

/// How long the first stretch without recording is. Most comparisons end
/// within it, and allocate nothing.
const FIRST_STRETCH: usize = 1 << 10;

/// How much longer a stretch without recording is than the one with it that
/// follows.
const SHARE: usize = 64;

/// The stretch after which a walk is long: about 2^20 pairs.
const LONG_STRETCH: usize = 1 << 19;

/// How many items a long worklist has.
const LONG_WORKLIST: usize = 1 << 16;

pub(super) struct Entered {
    /// How many pairs are left of a stretch without recording.
    unrecorded: usize,
    /// How many new pairs are left of the stretch with recording after it.
    to_record: usize,
    /// How long this stretch without recording was.
    stretch: usize,
    /// Each object recorded, and another of its class; none at the end.
    classes: FxHashMap<u64, u64>,
}

impl Entered {
    #[inline]
    pub(super) fn new() -> Entered {
        Entered {
            unrecorded: FIRST_STRETCH,
            to_record: FIRST_STRETCH / SHARE,
            stretch: FIRST_STRETCH,
            classes: FxHashMap::default(),
        }
    }

    /// The walk is about to enter `a` and `b`, two objects that are not the
    /// same: whether it is known to have entered them before, and is to pass
    /// over them. `worklist` is how many items are on the walk's worklist.
    #[inline]
    pub(super) fn again(&mut self, a: TaggedValue, b: TaggedValue, worklist: usize) -> bool {
        if self.unrecorded > 0 {
            self.unrecorded -= 1;
            return false;
        }
        self.record(a.raw(), b.raw(), worklist)
    }

    #[cold]
    #[inline(never)]
    fn record(&mut self, a: u64, b: u64, worklist: usize) -> bool {
        if worklist >= LONG_WORKLIST && self.stretch >= LONG_STRETCH {
            self.to_record = usize::MAX;
        }
        let (a, b) = (self.class_of(a), self.class_of(b));
        if a == b {
            return true;
        }
        self.classes.insert(a, b);
        self.to_record -= 1;
        if self.to_record == 0 {
            self.stretch = self.stretch.saturating_mul(2);
            self.unrecorded = self.stretch;
            self.to_record = self.stretch / SHARE;
        }
        false
    }

    /// The object that stands for the class of `object`. The way to it is
    /// made half as long each time that it is gone.
    fn class_of(&mut self, mut object: u64) -> u64 {
        while let Some(&next) = self.classes.get(&object) {
            let Some(&after) = self.classes.get(&next) else {
                return next;
            };
            self.classes.insert(object, after);
            object = after;
        }
        object
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::Heap;

    /// A generator of the test's own (xorshift), the same at every run.
    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 33) as usize % n
        }
    }

    fn leaf(n: usize) -> TaggedValue {
        TaggedValue::fixnum(n as i64)
    }

    /// For each object of a graph, its kind and where its two fields lead: to
    /// an object, or to a leaf's number.
    type Shape = Vec<(usize, [Result<usize, usize>; 2])>;

    fn small_shape(random: &mut Random) -> Shape {
        let (count, leaves) = (1 + random.below(12), 1 + random.below(9));
        let one_kind = random.below(3) > 0;
        (0..count)
            .map(|_| {
                let kind = if one_kind { 0 } else { random.below(3) };
                let field = |random: &mut Random| {
                    if random.below(10) < leaves {
                        // Two leaves, and one far more often than the other.
                        Err(random.below(12) / 11)
                    } else {
                        Ok(random.below(count))
                    }
                };
                (kind, [field(random), field(random)])
            })
            .collect()
    }

    /// The shape with `copies` of each object, each field leading to any copy
    /// of what it led to, so that all copies are equal; now and then one leaf
    /// is another.
    fn copied(shape: &Shape, copies: usize, random: &mut Random) -> Shape {
        let mut large: Shape = Vec::new();
        for &(kind, fields) in shape {
            for _ in 0..copies {
                let fields = fields.map(|field| field.map(|i| i * copies + random.below(copies)));
                large.push((kind, fields));
            }
        }
        if random.below(2) == 0 {
            let at = random.below(large.len());
            large[at].1[0] = Err(2);
        }
        large
    }

    fn build(heap: &mut Heap, shape: &Shape, record_type: TaggedValue) -> Vec<TaggedValue> {
        let zero = leaf(0);
        let objects: Vec<_> = shape
            .iter()
            .map(|&(kind, _)| match kind {
                0 => heap.alloc_pair(zero, zero),
                1 => heap.alloc_vector(vec![zero, zero]),
                _ => heap.alloc_record(record_type, &[zero, zero]),
            })
            .collect();
        for (&object, &(kind, fields)) in objects.iter().zip(shape) {
            let [x, y] = fields.map(|field| field.map_or_else(leaf, |i| objects[i]));
            match kind {
                0 => {
                    heap.set_car(object, x);
                    heap.set_cdr(object, y);
                }
                1 => {
                    heap.vector_set(object, 0, x);
                    heap.vector_set(object, 1, y);
                }
                _ => {
                    heap.write_record_field(object, 0, x).unwrap();
                    heap.write_record_field(object, 1, y).unwrap();
                }
            }
        }
        objects
    }

    /// Which objects differ, by the definition: two do where their kinds do,
    /// or a field of theirs does. That is asked again of all pairs until no
    /// answer changes.
    fn differing(shape: &Shape) -> Vec<Vec<bool>> {
        let n = shape.len();
        let mut differ = vec![vec![false; n]; n];
        loop {
            let mut changed = false;
            for i in 0..n {
                for j in 0..n {
                    let ((kind, x), (other, y)) = (shape[i], shape[j]);
                    let now = kind != other
                        || x.iter().zip(&y).any(|fields| match fields {
                            (Ok(i), Ok(j)) => differ[*i][*j],
                            (Err(i), Err(j)) => i != j,
                            _ => true,
                        });
                    changed |= now != differ[i][j];
                    differ[i][j] = now;
                }
            }
            if !changed {
                return differ;
            }
        }
    }

    #[test]
    fn equal_of_random_graphs_is_what_the_definition_says() {
        let mut heap = Heap::new();
        let record_type = heap.alloc_record_type("t", &["x", "y"]);
        let mut random = Random(0x1323);
        let mut equal = [0; 2];
        for round in 0..if cfg!(miri) { 5 } else { 3_000 } {
            let mut shape = small_shape(&mut random);
            // Few of the large ones, as the definition is slow.
            let large = round % 50 == 49;
            if large {
                shape = copied(&shape, 20, &mut random);
            }
            let (objects, differ) = (build(&mut heap, &shape, record_type), differing(&shape));
            let n = objects.len();
            for i in 0..n {
                for j in 0..n {
                    if large && random.below(20) > 0 {
                        continue;
                    }
                    let answer = heap.tagged_values_equal(objects[i], objects[j]);
                    assert_eq!(answer, !differ[i][j], "{i} and {j} of {shape:?}");
                    equal[usize::from(large)] += usize::from(answer && i != j);
                }
            }
        }
        if !cfg!(miri) {
            assert!(equal[0] > 5_000 && equal[1] > 2_000, "{equal:?}");
        }
    }

    /// A long walk with a long worklist enters no new pair twice, and one with
    /// a short worklist goes on in turns.
    #[test]
    fn a_long_walk_with_a_long_worklist_records_everything() {
        for (worklist, all) in [(LONG_WORKLIST, true), (LONG_WORKLIST - 1, false)] {
            let mut entered = Entered::new();
            let mut again =
                |i: i64| entered.again(TaggedValue::fixnum(i), TaggedValue::fixnum(-i), worklist);
            // The first long stretch, and the ones before it, are over.
            let long = 1 << 21;
            for i in 1..=long {
                again(i);
            }
            let recorded = (long + 1..2 * long).filter(|&i| !again(i) && again(i));
            assert_eq!(recorded.count() as i64 == long - 1, all, "{worklist}");
        }
    }

    /// How many pairs a walk around two rings enters until it stops.
    fn walked(one: u64, other: u64) -> u64 {
        let mut entered = Entered::new();
        let object = |ring: u64, i| TaggedValue::fixnum((ring << 32 | i) as i64);
        (0..)
            .find(|i| entered.again(object(1, i % one), object(2, i % other), 0))
            .unwrap()
    }

    #[test]
    fn a_walk_around_a_ring_ends_soon() {
        assert_eq!(walked(1, 1), FIRST_STRETCH as u64 + 1);
        for (one, other) in [(2, 2), (3, 7), (100, 100), (1_000, 1_001), (5_000, 1)] {
            // The stretch without recording before the last with it is at most
            // twice as long as it has to be, and all before it as long again.
            let enough = 2 * SHARE as u64 * (one + other) + FIRST_STRETCH as u64;
            let steps = walked(one, other);
            assert!(steps <= 2 * enough + enough / 16, "{one}, {other}: {steps}");
        }
    }
}
