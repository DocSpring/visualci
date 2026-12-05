"""Tests for pdf_allowlist.py: python3 -m unittest scripts/ci/test_pdf_allowlist.py"""

import hashlib
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(__file__))
from pdf_allowlist import check, check_commits  # noqa: E402

PDF = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj\n<< >>\nendobj\n"
DIGEST = hashlib.sha256(PDF).hexdigest()


class Check(unittest.TestCase):
    def test_a_listed_pdf_with_its_bytes_passes(self):
        self.assertEqual(check({"f/a.pdf": PDF}, f"# comment\nf/a.pdf\t{DIGEST}\tsynthetic\n"), [])

    def test_an_unlisted_pdf_fails_whatever_its_name(self):
        for path in ["f/a.pdf", "f/A.PDF", "f/renamed.bin"]:
            problems = check({path: PDF}, "")
            self.assertEqual(len(problems), 1, path)
            self.assertIn("not on .pdf-allowlist", problems[0])

    def test_a_changed_pdf_fails(self):
        problems = check({"f/a.pdf": PDF + b"x"}, f"f/a.pdf\t{DIGEST}\tsynthetic\n")
        self.assertIn("its bytes changed", problems[0])

    def test_an_entry_whose_file_is_gone_fails(self):
        problems = check({}, f"f/a.pdf\t{DIGEST}\tsynthetic\n")
        self.assertIn("isn't in the repository", problems[0])

    def test_a_line_without_provenance_fails(self):
        problems = check({"f/a.pdf": PDF}, f"f/a.pdf\t{DIGEST}\n")
        self.assertIn("expected path<TAB>sha256<TAB>provenance", problems[0])

    def test_text_mentioning_a_pdf_header_is_not_a_pdf(self):
        self.assertEqual(check({"gen.py": b'out = b"%PDF-1.7\\n"\n'}, ""), [])

    def test_a_pdf_that_is_valid_utf8_is_caught_whatever_its_name(self):
        text_pdf = b"%PDF-1.4\n1 0 obj << >> endobj\n"
        self.assertEqual(len(check({"notes.txt": text_pdf}, "")), 1)
        self.assertEqual(len(check({"junk.bin": b"garbage\r\n" + text_pdf}, "")), 1)


class CheckCommits(unittest.TestCase):
    def test_a_pdf_added_then_deleted_is_caught(self):
        problems = check_commits([("a" * 40, "f/customer.pdf", PDF)], "")
        self.assertEqual(len(problems), 1)
        self.assertIn("f/customer.pdf", problems[0])

    def test_an_earlier_version_of_a_listed_pdf_is_caught(self):
        problems = check_commits([("a" * 40, "f/a.pdf", PDF + b"old")], f"f/a.pdf\t{DIGEST}\tsynthetic\n")
        self.assertEqual(len(problems), 1)

    def test_listed_pdfs_and_other_files_pass(self):
        changes = [("a" * 40, "f/a.pdf", PDF), ("a" * 40, "src/x.rs", b'let pdf = b"%PDF-1.4";\n')]
        self.assertEqual(check_commits(changes, f"f/a.pdf\t{DIGEST}\tsynthetic\n"), [])


if __name__ == "__main__":
    unittest.main()
