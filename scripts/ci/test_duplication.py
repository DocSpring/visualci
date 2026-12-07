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
        self.assertEqual(check.verdict(4367, 4500), ([], []))
        self.assertEqual(check.verdict(4500, 4500), ([], []))
        self.assertEqual(check.verdict(4301, 4500), ([], []), "the allowance for 4301 is still 4500")

    def test_more_fails(self):
        [message], [] = check.verdict(4501, 4500)
        self.assertIn("4501 duplicated lines, more than 4500", message)

    def test_a_lower_allowance_only_says_to_lower_it(self):
        [], [message] = check.verdict(4250, 4500)
        self.assertIn("from 4500 to 4400", message)

    def test_the_allowance_keeps_a_margin(self):
        self.assertEqual(check.allowance(4367), 4500)
        self.assertEqual(check.allowance(4300), 4400)


if __name__ == "__main__":
    unittest.main()
