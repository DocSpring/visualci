"""Tests of scripts/ci/check_lockstep.py: python3 -m unittest scripts/ci/test_check_lockstep.py"""

import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "check_lockstep.py")


def check(*packages):
    """The script's exit status and output for a Cargo.lock holding these (name, version) packages."""
    with tempfile.NamedTemporaryFile("w", suffix=".lock", delete=False) as f:
        f.write("".join(f'[[package]]\nname = "{n}"\nversion = "{v}"\n\n' for n, v in packages))
    try:
        r = subprocess.run([sys.executable, SCRIPT, f.name], capture_output=True, text=True)
    finally:
        os.unlink(f.name)
    return r.returncode, r.stdout


class Lockstep(unittest.TestCase):
    def test_matching_versions_pass(self):
        self.assertEqual(check(("rmcp", "3.12.1"), ("rmcp-macros", "3.12.1"), ("serde", "1.0.0")), (0, ""))

    def test_a_newer_macros_crate_fails_and_says_the_fix(self):
        code, said = check(("rmcp", "3.12.1"), ("rmcp-macros", "3.13.0"))
        self.assertEqual(code, 1)
        self.assertIn("rmcp 3.12.1 with rmcp-macros 3.13.0", said)
        self.assertIn("cargo update -p rmcp-macros --precise 3.12.1", said)

    def test_a_lockfile_without_the_pair_passes(self):
        self.assertEqual(check(("rmcp", "3.12.1"))[0], 0)
        self.assertEqual(check(("serde", "1.0.0"))[0], 0)

    def test_the_repository_lockfile_passes(self):
        lock = os.path.join(os.path.dirname(os.path.dirname(HERE)), "Cargo.lock")
        r = subprocess.run([sys.executable, SCRIPT, lock], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout), (0, ""))


if __name__ == "__main__":
    unittest.main()
