"""The GitHub Action in a cancelled job (clients/github-action/action.yml): with `if: always()`, its steps still run
after a merge queue or a newer push cancelled the job, before the tests wrote their snapshots. It sends nothing then:
a notice, no build, and no upload failing on a missing folder (fleetlayer's iPhone build #3812, 10 Dec 2026)."""

import os
import pathlib
import subprocess
import tempfile
import unittest

import yaml

ACTION = pathlib.Path(__file__).resolve().parents[2] / "clients" / "github-action" / "action.yml"


def steps():
    return yaml.safe_load(ACTION.read_text())["runs"]["steps"]


def check_the_token(job_status, mode=""):
    """Run the token check as GitHub would: its outputs and what it printed."""
    step = next(s for s in steps() if s.get("id") == "token")
    with tempfile.TemporaryDirectory() as temp:
        output = pathlib.Path(temp) / "output"
        output.write_text("")
        env = {
            "PATH": os.environ["PATH"],
            "GITHUB_OUTPUT": str(output),
            "TOKEN": "vci_project_token",
            "EVENT": "pull_request",
            "REPO": "acme/web",
            "HEAD_REPO": "acme/web",
            "MODE": mode,
            "JOB_STATUS": job_status,
        }
        done = subprocess.run(["bash", "-e", "-c", step["run"]], env=env, check=True, capture_output=True, text=True)
        outputs = dict(line.split("=", 1) for line in output.read_text().splitlines() if "=" in line)
    return outputs, done.stdout


class ACancelledJob(unittest.TestCase):
    def test_sends_nothing_and_says_why(self):
        for mode in ("", "local"):
            outputs, printed = check_the_token("cancelled", mode)
            self.assertEqual(outputs.get("skipped"), "true", mode)
            self.assertIn("::notice title=VisualCI skipped::This job was cancelled", printed)
            self.assertIn("if: !cancelled()", printed)

    def test_a_running_or_failed_job_still_sends(self):
        for status in ("success", "failure"):
            outputs, printed = check_the_token(status)
            self.assertEqual(outputs.get("skipped"), "false", status)
            self.assertNotIn("cancelled", printed)

    def test_every_later_step_waits_on_the_token_check(self):
        # A step that skipped=true doesn't stop would still run in a cancelled job: each one names it, or needs an
        # output only a step that names it can give (the build's id, a fork's proof)
        gates = ("steps.token.outputs.skipped == 'false'", "steps.build.outputs.", "steps.fork.outputs.")
        for step in steps()[1:]:
            condition = str(step.get("if", ""))
            self.assertTrue(any(g in condition for g in gates), f"{step['name']}: {condition!r}")


if __name__ == "__main__":
    unittest.main()
