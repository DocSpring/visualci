"""Tests of scripts/ci/check_required_checks.py: python3 -m unittest scripts/ci/test_required_checks.py"""

import importlib.util
import os
import unittest

spec = importlib.util.spec_from_file_location(
    "check_required_checks", os.path.join(os.path.dirname(os.path.abspath(__file__)), "check_required_checks.py")
)
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)

WORKFLOW = """name: CI
on:
  pull_request:
jobs: # every job
  lint:
    runs-on: ubuntu-latest
# a comment between jobs

  action-os:
    if: github.actor != 'dependabot[bot]'
    strategy:
      matrix:
        os: [windows-latest, macos-latest]
  action-install:
    strategy:
      matrix:
        os: [ubuntu-latest]
  matrices:
    needs: [action-os, action-install]
    if: always()
  visual:
    needs:
      - lint
    if: ${{ !cancelled() }}
  deploy:
    if: github.ref == 'refs/heads/main' && github.event_name != 'pull_request'
"""


def rules(*names):
    checks = [{"context": n, "integration_id": 15368} for n in names]
    return [{"type": "pull_request"}, {"type": "required_status_checks", "parameters": {"required_status_checks": checks}}]


class RequiredChecks(unittest.TestCase):
    def test_reads_the_jobs(self):
        jobs = check.jobs(WORKFLOW)
        self.assertEqual(sorted(jobs), ["action-install", "action-os", "deploy", "lint", "matrices", "visual"])
        self.assertTrue(jobs["action-os"]["matrix"])
        self.assertEqual(jobs["matrices"]["needs"], ["action-os", "action-install"])
        self.assertEqual(jobs["visual"]["needs"], ["lint"])

    def test_passes_when_every_pull_request_job_is_required(self):
        self.assertEqual(check.problems(WORKFLOW, rules("lint", "matrices", "visual", "VisualCI")), [])

    def test_a_job_the_ruleset_doesnt_require_fails(self):
        # #589 merged with `clients` red: it wasn't required (9 Dec 2026)
        found = check.problems(WORKFLOW, rules("lint", "matrices"))
        self.assertEqual(found, ["visual runs on pull requests but main's ruleset doesn't require it: add it to the ruleset"])

    def test_a_matrix_job_outside_the_gate_fails(self):
        workflow = WORKFLOW.replace("needs: [action-os, action-install]", "needs: [action-os]")
        found = check.problems(workflow, rules("lint", "matrices", "visual"))
        self.assertEqual(len(found), 1)
        self.assertIn("action-install is a matrix job", found[0])

    def test_a_job_new_in_this_change_neednt_be_required_yet(self):
        base = WORKFLOW.replace("  matrices:\n    needs: [action-os, action-install]\n    if: always()\n", "")
        self.assertEqual(check.problems(WORKFLOW, rules("lint", "visual"), base), [])
        self.assertNotEqual(check.problems(WORKFLOW, rules("lint", "visual")), [])

    def test_a_job_that_also_runs_on_pull_requests_isnt_main_only(self):
        workflow = WORKFLOW.replace(
            "if: github.ref == 'refs/heads/main' && github.event_name != 'pull_request'",
            "if: github.ref == 'refs/heads/main' || github.event_name == 'pull_request'",
        )
        self.assertIn("deploy runs on pull requests", check.problems(workflow, rules("lint", "matrices", "visual"))[0])

    def test_reads_any_valid_way_of_writing_a_job(self):
        # Folded conditions, a scalar `needs`, a list at another indent (as generators write them), and a strategy
        # with no matrix: the text parser misread each of these.
        workflow = """jobs:
    lint:
        runs-on: ubuntu-latest
    visual:
        needs:
            - lint
        if: >-
            !cancelled()
    deploy:
        needs: lint
        if: >-
            github.ref == 'refs/heads/main' &&
            github.event_name != 'pull_request'
    pinned:
        strategy:
            fail-fast: false
"""
        jobs = check.jobs(workflow)
        self.assertEqual(jobs["visual"]["needs"], ["lint"])
        self.assertEqual(jobs["deploy"]["needs"], ["lint"])
        self.assertTrue(check.main_only(jobs["deploy"]["if"]))
        self.assertFalse(jobs["pinned"]["matrix"])
        self.assertEqual(
            check.problems(workflow, rules("lint", "visual")),
            [
                "no `matrices` job: the matrix jobs' checks can't be required by name",
                "pinned runs on pull requests but main's ruleset doesn't require it: add it to the ruleset",
            ],
        )

    def test_a_broken_workflow_fails_naming_the_parse_error(self):
        found = check.problems("jobs:\n  lint: [unclosed\n", rules("lint"))
        self.assertEqual(len(found), 1)
        self.assertTrue(found[0].startswith(f"couldn't read the jobs of {check.WORKFLOW}: it isn't valid YAML: "), found)
        self.assertIn("line", found[0])

    def test_a_needs_that_isnt_names_fails_readably(self):
        found = check.problems("jobs:\n  lint:\n    needs: 123\n", rules("lint"))
        self.assertEqual(found, [f"couldn't read the jobs of {check.WORKFLOW}: job lint's needs isn't a job name or a list of them: 123"])

    def test_a_broken_base_workflow_fails_too(self):
        found = check.problems(WORKFLOW, rules("lint", "matrices", "visual"), "jobs: [unclosed\n")
        self.assertEqual(len(found), 1)
        self.assertIn("base commit's", found[0])

    def test_nothing_read_fails(self):
        self.assertEqual(
            check.problems("name: CI\n", rules("lint")), [f"couldn't read the jobs of {check.WORKFLOW}: it has no `jobs:` map"]
        )


if __name__ == "__main__":
    unittest.main()
