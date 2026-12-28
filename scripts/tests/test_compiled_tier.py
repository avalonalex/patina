"""scripts/compiled_tier.sh: a lane that asks for compiled code fails without it."""
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


class CompiledTier(unittest.TestCase):
    def lane(self, answer, **settings):
        """Whether a lane goes on, and the backends it runs, where the
        interpreter is a script that does `answer`."""
        with tempfile.TemporaryDirectory() as scratch:
            binary = Path(scratch) / 'patina'
            binary.write_text(f'#!/bin/bash\n{answer}\n')
            binary.chmod(0o755)
            run = subprocess.run(
                ['bash', '-euc', '. scripts/compiled_tier.sh; require_compiled_tier "$0"; '
                                 'echo "backends: ${#LANE_BACKENDS[@]}"', binary],
                cwd=ROOT, env={'PATH': '/usr/bin:/bin', **settings}, capture_output=True, text=True)
        return run.returncode == 0, run.stdout.strip().splitlines()[-1]

    def test_without_the_tier_a_lane_runs_both_backends_and_asks_nothing(self):
        self.assertEqual(self.lane('exit 1'), (True, 'backends: 2'))
        self.assertEqual(self.lane('exit 1', PATINA_JIT=''), (True, 'backends: 2'))

    def test_a_lane_goes_on_only_where_calls_stay_in_compiled_code(self):
        self.assertEqual(self.lane('echo "(eager 610 stays)"', PATINA_JIT='eager'), (True, 'backends: 1'))
        for answer in ('echo "(off 610 stays)"', 'echo "(eager 610 1972)"', 'exit 101'):
            self.assertFalse(self.lane(answer, PATINA_JIT='eager')[0], answer)

    def test_forced_exits_have_to_be_seen(self):
        both = 'if [ "${PATINA_JIT_EXIT:-}" ]; then echo "(eager 610 leaves)"; else echo "(eager 610 stays)"; fi'
        self.assertTrue(self.lane(both, PATINA_JIT='eager', PATINA_JIT_EXIT='7')[0])
        self.assertFalse(self.lane('echo "(eager 610 stays)"', PATINA_JIT='eager', PATINA_JIT_EXIT='7')[0])


if __name__ == '__main__':
    unittest.main()
