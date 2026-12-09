"""scripts/ci/check_md_width.py: a long line fails, outside code blocks and tables."""
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(__file__))
import check_md_width  # noqa: E402


class LongLines(unittest.TestCase):
    def lines(self, text):
        with tempfile.NamedTemporaryFile("w", suffix=".md", delete=False) as f:
            f.write(text)
        self.addCleanup(os.unlink, f.name)
        return list(check_md_width.long_lines(f.name))

    def test_a_long_line_in_a_paragraph_fails(self):
        self.assertEqual(self.lines("short\n" + "x" * 121 + "\n"), [(2, 121)])

    def test_120_passes(self):
        self.assertEqual(self.lines("x" * 120 + "\n"), [])

    def test_code_blocks_and_tables_are_left_alone(self):
        self.assertEqual(self.lines("```\n" + "x" * 200 + "\n```\n| " + "y" * 200 + " |\n"), [])


if __name__ == "__main__":
    unittest.main()
