"""Tests for check_doc_versions.py: python3 -m unittest scripts/ci/test_check_doc_versions.py"""

import importlib.util
import os
import unittest

_spec = importlib.util.spec_from_file_location(
    "check_doc_versions", os.path.join(os.path.dirname(os.path.abspath(__file__)), "check_doc_versions.py")
)
check = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(check)

PACKAGES = {"@visualci-com/gallery": "0.11.1", "@visualci-com/cypress": "0.1.0"}


def run(text):
    return list(check.problems("doc.md", text, "0.2.96", PACKAGES))


class DocVersions(unittest.TestCase):
    def test_released_versions_and_known_packages_pass(self):
        text = "Needs CLI 0.2.96 or later.\nThe CLI reads it from version 0.2.46.\nnpm i @visualci-com/gallery@0.11.1 @visualci-com/cypress"
        self.assertEqual(run(text), [])

    def test_a_cli_version_newer_than_the_workspace_fails(self):
        self.assertEqual(len(run("pdfs needs CLI 0.2.97")), 1)
        self.assertEqual(len(run("pdfs needs CLI v0.3.0")), 1)
        self.assertIn("newer than the workspace's 0.2.96", run("The CLI reads it from version 0.2.100.")[0])

    def test_version_on_a_line_not_about_the_cli_is_left_alone(self):
        self.assertEqual(run("Postgres version 17.0.0 or later"), [])

    def test_an_unknown_package_fails(self):
        self.assertIn("no package.json in the repo", run("npm i @visualci-com/jest")[0])

    def test_a_package_version_newer_than_its_package_json_fails(self):
        self.assertIn("newer than its package.json's 0.11.1", run("@visualci-com/gallery@0.12.0")[0])

    def test_versions_compare_as_numbers(self):
        self.assertEqual(run("CLI 0.2.10"), [])


if __name__ == "__main__":
    unittest.main()
