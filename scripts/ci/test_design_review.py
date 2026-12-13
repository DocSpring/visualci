"""Tests for design_review.py: python3 -m unittest scripts/ci/test_design_review.py"""

import importlib.util
import os
import unittest

_spec = importlib.util.spec_from_file_location(
    "design_review", os.path.join(os.path.dirname(os.path.abspath(__file__)), "design_review.py")
)
design_review = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(design_review)


class DesignReview(unittest.TestCase):
    def test_no_visible_change_passes_without_the_line(self):
        self.assertIsNone(design_review.check("", ["scripts/ci/lint.sh", "app/src/jobs/run.rs"]))

    def test_tests_alone_are_not_visible(self):
        files = ["frontend/src/__tests__/Build.test.tsx", "frontend/src/lib/x.test.ts", "app/src/mcp/args_tests.rs"]
        self.assertIsNone(design_review.check(None, files))

    def test_a_visible_change_without_the_line_fails_and_lists_the_files(self):
        error = design_review.check("Fixes the toast.", ["frontend/src/components/Toast.tsx", "README.md"])
        self.assertIn("frontend/src/components/Toast.tsx", error)
        self.assertNotIn("README.md", error)

    def test_each_visible_area_counts(self):
        for f in ["app/src/notify/render.rs", "app/src/mcp/tools_uploads.rs", "app/resources/views/vendor/oauth/authorize.html"]:
            self.assertIsNotNone(design_review.check("", [f]), f)

    def test_the_line_in_its_common_forms_passes(self):
        for body in [
            "Summary.\n\nDesign review: craftsman@agents approved build 5861",
            "- design review: none needed, a test id moved",
            "**Design review:** coordinator, build 5900",
            "> Design review: craftsman",
        ]:
            self.assertIsNone(design_review.check(body, ["frontend/src/App.tsx"]), body)

    def test_an_empty_or_buried_mention_does_not_count(self):
        for body in ["Design review:", "Design review:   \nmore", "This still needs a design review: later"]:
            self.assertIsNotNone(design_review.check(body, ["frontend/src/App.tsx"]), body)


if __name__ == "__main__":
    unittest.main()
