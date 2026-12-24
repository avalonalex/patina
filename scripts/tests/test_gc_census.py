"""The census script's payload shares (#931): what it reads of
SHARED_PAYLOADS and DROP_PAYLOADS (#1027), and the shares it computes from a
summary's variant counts and Drop flags, in all and by kind."""
import sys
import unittest
from unittest import mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import gc_census  # noqa: E402


class SharedVariants(unittest.TestCase):
    def test_the_list_is_read_by_variant_with_comments_skipped(self):
        text = '''
const OTHER: &[&str] = &["Nope.0"];
const SHARED_PAYLOADS: &[&str] = &[
    "Continuation.k",
    // "Commented.out",
    "Macro.body",
    "Macro.relinks", // a trailing comment "Trailing.x"
    "Symbol.0",
];
'''
        self.assertEqual(gc_census.shared_variants(text), ['Continuation', 'Macro', 'Symbol'])

    def test_a_list_on_its_declarations_line_is_read(self):
        # rustfmt puts a short list on one line, as it did when 5c.3 left
        # two entries: the parser skipped the declaration's line.
        text = '''
const SHARED_PAYLOADS: &[&str] = &["Procedure.0", "Symbol.0"];
const OTHER: &[&str] = &["Nope.0"];
'''
        self.assertEqual(gc_census.shared_variants(text), ['Procedure', 'Symbol'])

    def test_an_empty_list_is_read_and_a_missing_one_is_an_error(self):
        # So that the real list's emptiness is read, not a failure to read.
        self.assertEqual(gc_census.shared_variants('const SHARED_PAYLOADS: &[&str] = &[];\n'), [])
        with self.assertRaises(ValueError):
            gc_census.shared_variants('const OTHER: &[&str] = &["Nope.0"];\n')

    def test_the_real_list_is_empty(self):
        # Ruling Q1 (a) of 2026-12-04 (#1027) left three for stage 5 to take
        # off: `VmCode` went at 5c.3, `Procedure` at 5c.5 and `Symbol`, the
        # last, at 5c.6 (#1055).
        self.assertEqual(gc_census.shared_variants(), [])


class DropListed(unittest.TestCase):
    def test_the_list_is_read_by_variant_with_owners_and_comments_skipped(self):
        text = '''
const DROP_PAYLOADS: &[(&str, &str)] = &[
    ("BigInt.0", "5d"),
    // ("Commented.out", "5c"),
    ("Exception.kind", "5c"),
    ("Exception.message", "5c"), // trailing ("Trailing.x", "5c")
];
'''
        self.assertEqual(gc_census.drop_listed_variants(text), ['BigInt', 'Exception'])

    def test_a_checkout_without_the_list_reads_none(self):
        self.assertIsNone(gc_census.drop_listed_variants('const SHARED_PAYLOADS: &[&str] = &[];'))

    def test_a_reshaped_head_still_parses(self):
        text = 'pub(crate) const DROP_PAYLOADS: &[(&str, Owner)] =\n    &[\n    ("BigInt.0", Owner::S5d),\n];'
        self.assertEqual(gc_census.drop_listed_variants(text), ['BigInt'])

    def test_a_list_named_but_not_parsed_is_an_error(self):
        with self.assertRaises(ValueError):
            gc_census.drop_listed_variants('static DROP_PAYLOADS: Vec<Owner> = vec![];')

    def test_the_real_list_is_read(self):
        # Empty since 5d.6 (#1056): the last kinds left the object arena.
        self.assertEqual(gc_census.drop_listed_variants(), [])

    def test_the_real_list_holds_every_shared_variant(self):
        self.assertLessEqual(set(gc_census.shared_variants()), set(gc_census.drop_listed_variants()))


def summary(obj_variant, drops, vectors=0, strings=0, pairs=0):
    names = ['Real', 'Symbol', 'Procedure', 'Identifier']
    return {'variant_names': names, 'obj_variant': obj_variant, 'variant_drop': drops,
            'alloc_by_arena': [pairs, vectors, strings, sum(obj_variant)],
            'alloc_total': pairs + vectors + strings + sum(obj_variant)}


class Shares(unittest.TestCase):
    def setUp(self):
        # Lists of the test's own: stage 5 takes the checkout's apart.
        for name in ('shared_variants', 'drop_listed_variants'):
            patch = mock.patch.object(gc_census, name, lambda text=None: ['Procedure', 'Symbol'])
            patch.start()
            self.addCleanup(patch.stop)

    def test_the_shares_count_objects_and_slots(self):
        # 10 objects: 2 Real (no Drop), 3 Symbol (Drop, shared), 4
        # Procedure (Drop, shared), 1 Identifier (neither); 5 vector and 5
        # string slots, which own a buffer; 20 pairs.
        d = summary([2, 3, 4, 1], [0, 1, 1, 0], vectors=5, strings=5, pairs=20)
        shares = gc_census.payload_shares({'w': d})
        self.assertAlmostEqual(shares['drop_share_objects'], 7 / 40)
        self.assertAlmostEqual(shares['drop_share_slots'], 17 / 40)
        self.assertAlmostEqual(shares['shared_share_objects'], 7 / 40)
        self.assertEqual(shares['drop_variants'], ['Symbol', 'Procedure'])
        self.assertEqual([n for n, _ in shares['drop_by_variant']], ['Procedure', 'Symbol'])
        self.assertAlmostEqual(shares['drop_by_variant'][0][1], 4 / 40)
        self.assertEqual([n for n, _ in shares['shared_by_variant']], ['Procedure', 'Symbol'])
        # Both are in DROP_PAYLOADS.
        self.assertEqual(shares['drop_unlisted'], [])

    def test_a_slot_that_owns_no_buffer_needs_no_drop(self):
        # GC stage 5d.3 (#1056): vectors and strings are in the blocks. A
        # binary that says so for one of them counts the other's slots.
        for flags, drop in (([0, 0], 7), ([0, 1], 12), ([1, 1], 17)):
            d = summary([2, 3, 4, 1], [0, 1, 1, 0], vectors=5, strings=5, pairs=20)
            d['slot_drop'] = flags
            shares = gc_census.payload_shares({'w': d})
            self.assertAlmostEqual(shares['drop_share_slots'], drop / 40)
            self.assertAlmostEqual(shares['drop_share_objects'], 7 / 40)

    def test_a_flag_seen_in_any_workload_counts(self):
        a = summary([1, 0, 0, 0], [0, 0, 0, 0])
        b = summary([0, 1, 0, 0], [0, 1, 0, 0])
        shares = gc_census.payload_shares({'a': a, 'b': b})
        self.assertEqual(shares['drop_variants'], ['Symbol'])

    def test_a_run_without_flags_gives_none(self):
        d = summary([1, 1, 1, 1], [0, 0, 0, 0])
        del d['variant_drop']
        self.assertIsNone(gc_census.payload_shares({'w': d})['drop_share_objects'])


if __name__ == '__main__':
    unittest.main()
