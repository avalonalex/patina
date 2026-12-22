"""The soak's arithmetic (#1053, 5a.13): the slope, the warm-up, the verdict
and the log reader, on synthetic majors; no interpreter needed."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

SOURCE = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('soak', SOURCE / 'scripts/run_soak.py')
soak = importlib.util.module_from_spec(spec)
spec.loader.exec_module(soak)

MIB = 1 << 20


def majors(count, live=2 * MIB, per_major=0, noise=0):
    """`count` majors numbered from 1, L growing `per_major` bytes a major,
    with a sawtooth of `noise` bytes, as collections land at different
    points of a round."""
    return [(n, live + per_major * n + (noise if n % 3 == 0 else 0)) for n in range(1, count + 1)]


class Slope(unittest.TestCase):
    def test_theil_sen_reads_a_line(self):
        xs = list(range(100))
        self.assertAlmostEqual(soak.theil_sen(xs, [7 * x + 3 for x in xs]), 7)

    def test_theil_sen_ignores_outliers(self):
        xs = list(range(100))
        ys = [1000] * 100
        ys[10] = ys[50] = ys[90] = 10 ** 9
        self.assertEqual(soak.theil_sen(xs, ys), 0)

    def test_theil_sen_strides_a_long_series(self):
        xs = list(range(10 * soak.SLOPE_POINTS))
        self.assertAlmostEqual(soak.theil_sen(xs, [2 * x for x in xs]), 2)


class Verdict(unittest.TestCase):
    def test_flat_passes(self):
        v = soak.slope_verdict(majors(400, noise=200 * 1024), rounds=10_000)
        self.assertNotIn('slope_failure', v)
        self.assertEqual(v['slope'], 0)

    def test_a_slope_past_the_tolerance_fails(self):
        # 300 tested majors at 8 KiB a major: 2.3 MiB, past the 1 MiB floor.
        v = soak.slope_verdict(majors(400, per_major=8 * 1024), rounds=10_000)
        self.assertIn('slope_failure', v)
        self.assertIn('past 1024 KiB', v['slope_failure'])

    def test_a_slope_inside_the_tolerance_passes(self):
        # 300 tested majors at 2 KiB a major: 0.6 MiB.
        v = soak.slope_verdict(majors(400, per_major=2 * 1024), rounds=10_000)
        self.assertNotIn('slope_failure', v)

    def test_the_tolerance_is_a_share_of_a_large_l(self):
        v = soak.slope_verdict(majors(400, live=100 * MIB), rounds=10_000)
        self.assertEqual(v['tolerance'], soak.TOLERANCE_SHARE * 100 * MIB)

    def test_warm_up_is_not_tested(self):
        # L climbs over the first fifth of the run, then is flat.
        series = [(n, MIB + min(n, 80) * 64 * 1024) for n in range(1, 401)]
        v = soak.slope_verdict(series, rounds=10_000)
        self.assertNotIn('slope_failure', v)
        self.assertEqual(v['tested'], 300)

    def test_too_few_majors_are_vacuous(self):
        v = soak.slope_verdict(majors(40), rounds=1000)
        self.assertIn('vacuous', v['slope_failure'])

    def test_an_empty_log_fails(self):
        self.assertIn('0 majors', soak.slope_verdict([], rounds=0)['slope_failure'])

    def test_the_floor_per_round_is_the_tolerance_over_the_window(self):
        v = soak.slope_verdict(majors(400), rounds=4000)
        self.assertAlmostEqual(v['floor_per_round'], MIB / 3000)


class Log(unittest.TestCase):
    def test_reads_the_first_heap_with_external_bytes(self):
        with tempfile.TemporaryDirectory() as d:
            log = Path(d) / 'gc.csv'
            log.write_text('heap,number,live_bytes,external_bytes\n'
                           '1,1,100,5\n2,1,999,0\n1,2,200,7\n')
            self.assertEqual(soak.read_log(log), [(1, 105), (2, 207)])

    def test_a_missing_log_is_empty(self):
        self.assertEqual(soak.read_log(Path('/nonexistent/gc.csv')), [])


class Round(unittest.TestCase):
    def test_a_library_every_tenth_round(self):
        self.assertNotIn('define-library', soak.round_text(9, 0))
        self.assertIn('define-library', soak.round_text(10, 0))

    def test_the_plant_is_only_there_when_asked_for(self):
        self.assertNotIn('soak-planted', soak.round_text(1, 0))
        self.assertIn('(make-string 64 #\\p)', soak.round_text(1, 64))

    def test_a_round_names_only_the_same_symbols(self):
        # A fresh symbol a round is sym-churn's shape, which that row holds:
        # only the round's numbers may differ.
        strip = lambda text: ''.join(c for c in text if not c.isdigit())
        self.assertEqual(strip(soak.round_text(11, 0)), strip(soak.round_text(13, 0)))


if __name__ == '__main__':
    unittest.main()
