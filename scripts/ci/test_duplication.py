"""Tests of scripts/ci/check_duplication.py's verdict: duplicated code only goes down."""

import importlib.util
import os
import unittest

spec = importlib.util.spec_from_file_location(
    "check_duplication", os.path.join(os.path.dirname(os.path.abspath(__file__)), "check_duplication.py")
)
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)


class Verdict(unittest.TestCase):
    def test_within_the_allowance_passes(self):
        self.assertEqual(check.verdict(4367, 4400), ([], []))
        self.assertEqual(check.verdict(4301, 4400), ([], []))

    def test_more_fails(self):
        [message], [] = check.verdict(4401, 4400)
        self.assertIn("4401 duplicated lines, more than 4400", message)

    def test_a_lower_hundred_only_says_to_lower_it(self):
        [], [message] = check.verdict(4250, 4400)
        self.assertIn("from 4400 to 4300", message)


if __name__ == "__main__":
    unittest.main()
