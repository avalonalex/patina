"""What the entry documents say of the workspace, held to the workspace (#597).

README.md and AGENTS.md each list the crates, README.md's badge names the Rust
version, and several documents give a `cargo run` command. All of these had
fallen behind: crates were missing, the badge asked for a version that cannot
build the code, and `cargo run --release` stops at "could not determine which
binary to run". lib/srfi/README.md's table is held to the libraries by
crates/patina-tests/tests/bundled_provenance.rs, which knows what is pinned.
"""

from pathlib import Path
import re
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]

# Records of what was once so, which keep the commands of their day.
HISTORY = re.compile(r'PRD/(ARCHIVE|study|phase\d|future)/|compat/vendor/')


def read(path):
    return (ROOT / path).read_text()


def crates():
    members = re.search(r'^members = \[(.*?)^\]', read('Cargo.toml'), re.M | re.S)[1]
    return sorted(re.findall(r'"crates/([\w-]+)"', members))


class Documents(unittest.TestCase):
    def test_every_list_of_the_crates_is_whole(self):
        self.assertGreater(len(crates()), 10)
        lists = {
            'README.md, "Workspace Structure"': re.findall(r'^(patina-[\w-]+) +→', read('README.md'), re.M),
            'README.md, "Project Structure"': re.findall(r'^│   [├└]── (patina-[\w-]+)/', read('README.md'), re.M),
            'AGENTS.md': re.findall(r'^    [├└]── (patina-[\w-]+)/', read('AGENTS.md'), re.M),
        }
        for where, listed in lists.items():
            self.assertEqual(sorted(listed), crates(), where)

    def test_the_badge_names_the_pinned_rust(self):
        channel = re.search(r'^channel = "([\d.]+)"', read('rust-toolchain.toml'), re.M)[1]
        self.assertIn('badge/rust-%s-' % channel, read('README.md'))

    def test_every_cargo_run_says_what_to_run(self):
        # The workspace has two binaries, so cargo asks which. (`cargo run`
        # alone in running text is the name of the command, not one to type.)
        files = subprocess.run(['git', 'ls-files', '*.md'], cwd=ROOT, text=True,
                               capture_output=True, check=True).stdout.splitlines()
        commands = 0
        for path in files:
            if HISTORY.match(path):
                continue
            for command in re.findall(r'^cargo run\b.*|`cargo run [^`]+`', read(path), re.M):
                commands += 1
                self.assertRegex(command, r' (-p|--package|--bin) ', path)
        self.assertGreater(commands, 5)


if __name__ == '__main__':
    unittest.main()
