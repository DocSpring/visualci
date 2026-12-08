"""Tests of scripts/ci/check_unused_exports.py's verdict: unused exports only go down."""

import importlib.util
import os
import unittest

spec = importlib.util.spec_from_file_location(
    "check_unused_exports", os.path.join(os.path.dirname(os.path.abspath(__file__)), "check_unused_exports.py")
)
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)


def names(exports=0, types=0):
    return {"exports": [f"a.ts: e{i}" for i in range(exports)], "types": [f"a.ts: T{i}" for i in range(types)]}


class Verdict(unittest.TestCase):
    def test_the_recorded_counts_pass(self):
        self.assertEqual(check.verdict("frontend", names(2, 1), {"exports": 2, "types": 1}), ([], []))

    def test_a_new_unused_export_fails_and_lists_them(self):
        [message], [] = check.verdict("frontend", names(3, 1), {"exports": 2, "types": 1})
        self.assertIn("3 unused exports, more than 2", message)
        self.assertIn("a.ts: e2", message)

    def test_fewer_only_says_to_lower_the_count(self):
        # Not a failure: two pull requests that each remove one and lower the line would leave main failing.
        [], [message] = check.verdict("frontend", names(2, 0), {"exports": 2, "types": 1})
        self.assertIn("lower its types count", message)
        self.assertIn("from 1 to 0", message)

    def test_a_package_without_a_line_says_what_to_add(self):
        [message], [] = check.verdict("scripts/new", names(1, 0), None)
        self.assertIn("add `scripts/new 1 0`", message)


class Found(unittest.TestCase):
    def test_it_reads_the_report_after_a_plugins_warnings(self):
        report = '[WARN] Missing pages directory: src/pages\n{"issues":[{"file":"a.mjs","exports":[{"name":"X"}],"types":[]}]}\n'
        self.assertEqual(check.found(report), {"exports": ["a.mjs: X"], "types": []})

    def test_a_run_at_the_root_counts_only_the_packages_files(self):
        report = '{"issues":[{"file":"frontend/a.mjs","exports":[{"name":"X"}]},{"file":"frontend-old/b.mjs","exports":[{"name":"Y"}]},{"file":"scripts/screenshots/c.mjs","types":[{"name":"T"}]}]}\n'
        self.assertEqual(check.found(report, "frontend"), {"exports": ["frontend/a.mjs: X"], "types": []})
        self.assertEqual(check.found(report, "scripts/screenshots"), {"exports": [], "types": ["scripts/screenshots/c.mjs: T"]})

    def test_no_report_says_so(self):
        with self.assertRaises(ValueError):
            check.found("[WARN] something\n")


class RootWorkspaces(unittest.TestCase):
    def test_the_root_knip_config_lists_its_packages(self):
        text = '// A comment\n{\n  // another\n  "$schema": "https://unpkg.com/knip@6/schema.json",\n  "workspaces": {".": {}, "frontend": {}, "scripts/screenshots": {}}\n}\n'
        self.assertEqual(check.root_workspaces(text), {"frontend", "scripts/screenshots"})

    def test_the_repositorys_config_covers_the_frontend_and_the_screenshot_scripts(self):
        root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "knip.jsonc")
        self.assertEqual(check.root_workspaces(open(root).read()), {"frontend", "scripts/screenshots"})


if __name__ == "__main__":
    unittest.main()
