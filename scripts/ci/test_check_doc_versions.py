"""Tests for check_doc_versions.py: python3 -m unittest scripts/ci/test_check_doc_versions.py"""

import importlib.util
import os
import unittest

_spec = importlib.util.spec_from_file_location(
    "check_doc_versions", os.path.join(os.path.dirname(os.path.abspath(__file__)), "check_doc_versions.py")
)
check = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(check)

# What npm has (and what this change publishes): no jest, and gallery only up to 0.11.1
NPM = {"@visualci-com/gallery": {"0.11.0", "0.11.1"}, "@visualci-com/cypress": {"0.1.0"}}


def run(text, npm=NPM):
    return list(check.problems("doc.md", text, "0.2.96", npm.get))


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

    def test_a_package_npm_does_not_have_fails(self):
        self.assertIn("isn't on npm", run("npm i @visualci-com/jest")[0])

    def test_a_version_npm_does_not_have_fails(self):
        self.assertIn("@visualci-com/gallery@0.12.0, which isn't on npm", run("@visualci-com/gallery@0.12.0")[0])

    def test_a_version_this_change_publishes_passes(self):
        published = {**NPM, "@visualci-com/gallery": NPM["@visualci-com/gallery"] | {"0.12.0"}}
        self.assertEqual(run("@visualci-com/gallery@0.12.0", published), [])

    def test_a_package_npm_does_not_know_is_none_and_an_outage_raises(self):
        def answer(status):
            def urlopen(request, timeout):
                raise check.urllib.error.HTTPError(request.full_url, status, "x", {}, None)
            return urlopen
        real = check.urllib.request.urlopen
        try:
            check.urllib.request.urlopen = answer(404)
            self.assertIsNone(check.registry("@visualci-com/jest"))
            check.urllib.request.urlopen = answer(503)
            with self.assertRaises(check.urllib.error.HTTPError):
                check.registry("@visualci-com/gallery")
        finally:
            check.urllib.request.urlopen = real

    def test_versions_compare_as_numbers(self):
        self.assertEqual(run("CLI 0.2.10"), [])


if __name__ == "__main__":
    unittest.main()
