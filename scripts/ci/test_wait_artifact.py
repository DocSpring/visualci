"""Tests of scripts/ci/wait_artifact.sh, with a stand-in for gh: python3 -m unittest scripts/ci/test_wait_artifact.py

The app job's first part waits there for the second part's coverage profiles. When the second part fails, is
cancelled or isn't in the run, the wait must end at once with its reason, never wait out the timeout.
"""

import json
import os
import stat
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "wait_artifact.sh")
JOB = "app (2/2)"
URL = "https://github.com/o/r/actions/runs/1/job/2"

# gh api <path> [--jq <filter>] and gh run download <run> -R <repo> -n <artifact> -D <dir>: answers each kind of request
# with the next of its answers (the last one again when they run out), and counts the requests. FAIL is a request that
# fails as a network timeout does, EMPTY one that answers nothing. A download's answer "ok" writes <artifact>.tgz into
# <dir>, refusing to write over one that's there, as gh does; "partial" writes it and then fails.
FAIL = {"__fail__": "dial tcp 140.82.114.5:443: i/o timeout"}
EMPTY = {"__empty__": True}
FAKE_GH = r"""#!/usr/bin/env python3
import json, os, subprocess, sys
args = sys.argv[1:]
assert args[0] in ("api", "run"), args
kind = "downloads" if args[0] == "run" else "artifacts" if "/artifacts" in args[1] else "jobs"
answers = json.load(open(os.path.join(os.environ["FAKE_GH"], kind + ".json")))
count_file = os.path.join(os.environ["FAKE_GH"], kind + ".count")
n = int(open(count_file).read()) if os.path.exists(count_file) else 0
open(count_file, "w").write(str(n + 1))
answer = answers[min(n, len(answers) - 1)]
if isinstance(answer, dict) and "__fail__" in answer:
    sys.stderr.write("Post https://api.github.com: " + answer["__fail__"] + "\n")
    sys.exit(1)
if isinstance(answer, dict) and "__empty__" in answer:
    sys.exit(0)
if kind == "downloads":
    assert args[1:3] == ["download", "1"] and args[args.index("-R") + 1] == "o/r", args
    out = os.path.join(args[args.index("-D") + 1], args[args.index("-n") + 1] + ".tgz")
    if os.path.exists(out):
        sys.exit("error downloading: " + out + " already exists")
    open(out, "w").write(answer)
    sys.exit("error downloading: connection reset" if answer == "partial" else 0)
body = json.dumps(answer)
if "--jq" in args:
    sys.stdout.write(subprocess.run(["jq", "-r", args[args.index("--jq") + 1]], input=body, capture_output=True, text=True, check=True).stdout)
else:
    sys.stdout.write(body)
"""


def artifacts(*counts):
    return [{"total_count": n} for n in counts]


def job(status, conclusion=None, failed_step=None, name=JOB):
    steps = [{"name": "Run scripts/ci/coverage.sh app", "conclusion": "failure" if failed_step else "success"}]
    if failed_step:
        steps[0]["name"] = failed_step
    return {"name": name, "status": status, "conclusion": conclusion, "steps": steps, "html_url": URL}


class WaitArtifact(unittest.TestCase):
    def wait(self, artifact_answers, job_answers, minutes="1", downloads=None):
        """The wait's result and how many times it listed the artifacts; with `downloads` (the download's answers), it
        downloads into a folder, and the result has the files there and how many downloads it tried."""
        with tempfile.TemporaryDirectory() as work:
            gh = os.path.join(work, "gh")
            with open(gh, "w") as f:
                f.write(FAKE_GH)
            os.chmod(gh, os.stat(gh).st_mode | stat.S_IEXEC)
            with open(os.path.join(work, "artifacts.json"), "w") as f:
                json.dump(artifact_answers, f)
            with open(os.path.join(work, "downloads.json"), "w") as f:
                json.dump(downloads or [], f)
            with open(os.path.join(work, "jobs.json"), "w") as f:
                json.dump([a if isinstance(a, dict) else {"jobs": a} for a in job_answers], f)
            env = dict(
                os.environ,
                PATH=work + os.pathsep + os.environ["PATH"],
                FAKE_GH=work,
                GITHUB_REPOSITORY="o/r",
                GITHUB_RUN_ID="1",
                GITHUB_RUN_ATTEMPT="1",
                WAIT_ARTIFACT_INTERVAL="0",
            )
            into = os.path.join(work, "into")
            args = [SCRIPT, "app-profiles", JOB, minutes] + ([into] if downloads is not None else [])
            result = subprocess.run(args, env=env, capture_output=True, text=True, timeout=30)
            with open(os.path.join(work, "artifacts.count")) as f:
                looks = int(f.read())
            if downloads is None:
                return result, looks
            tried = os.path.join(work, "downloads.count")
            tries = int(open(tried).read()) if os.path.exists(tried) else 0
            files = sorted(os.listdir(into)) if os.path.isdir(into) else []
            return result, looks, files, tries

    def test_the_artifact_there_ends_the_wait(self):
        result, looks = self.wait(artifacts(1), [[job("completed", "success")]])
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(looks, 1)

    def test_it_waits_while_the_other_part_runs(self):
        result, looks = self.wait(artifacts(0, 0, 0, 1), [[job("queued")], [job("in_progress")]])
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(looks, 4)

    def test_a_failed_part_ends_it_at_once_with_its_step(self):
        result, looks = self.wait(artifacts(0), [[job("completed", "failure", "Run scripts/ci/coverage.sh app")]])
        self.assertEqual(result.returncode, 1)
        self.assertEqual(looks, 1)
        self.assertIn('app (2/2) ended failure at step "Run scripts/ci/coverage.sh app"', result.stdout)
        self.assertIn(URL, result.stdout)

    def test_a_cancelled_part_ends_it_at_once(self):
        result, looks = self.wait(artifacts(0), [[job("in_progress")], [job("completed", "cancelled")]])
        self.assertEqual(result.returncode, 1)
        self.assertEqual(looks, 2)
        self.assertIn("app (2/2) ended cancelled without uploading app-profiles: " + URL, result.stdout)

    def test_a_skipped_part_ends_it_at_once(self):
        result, _ = self.wait(artifacts(0), [[job("completed", "skipped")]])
        self.assertEqual(result.returncode, 1)
        self.assertIn("ended skipped", result.stdout)

    def test_a_part_not_in_the_run_ends_it_at_once(self):
        result, looks = self.wait(artifacts(0), [[job("completed", "success", name="lint")]])
        self.assertEqual(result.returncode, 1)
        self.assertEqual(looks, 1)
        self.assertIn("app (2/2) isn't in this run", result.stdout)

    def test_a_passed_part_whose_artifact_never_shows_ends_it(self):
        result, looks = self.wait(artifacts(0), [[job("completed", "success")]])
        self.assertEqual(result.returncode, 1)
        self.assertEqual(looks, 2)
        self.assertIn("app (2/2) passed, but app-profiles isn't in the run", result.stdout)

    def test_a_part_still_waiting_when_the_time_runs_out_fails(self):
        result, _ = self.wait(artifacts(0), [[job("queued")]], minutes="0")
        self.assertEqual(result.returncode, 1)
        self.assertIn("app (2/2) (queued) hadn't uploaded app-profiles after 0 minutes", result.stdout)

    def test_a_request_that_times_out_is_tried_again(self):
        result, looks = self.wait([FAIL, {"total_count": 0}, {"total_count": 1}], [FAIL, [job("in_progress")]])
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(looks, 3)
        self.assertIn("didn't answer (Post https://api.github.com: dial tcp 140.82.114.5:443: i/o timeout", result.stderr)

    def test_an_empty_answer_is_tried_again(self):
        result, looks = self.wait([EMPTY, {"total_count": 0}, {"total_count": 1}], [EMPTY, [job("in_progress")]])
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(looks, 3)
        self.assertNotIn("integer expected", result.stderr)

    def test_an_api_that_never_answers_fails_when_the_time_runs_out(self):
        result, _ = self.wait([FAIL], [FAIL], minutes="0")
        self.assertEqual(result.returncode, 1)
        self.assertIn("app (2/2) (unknown) hadn't uploaded app-profiles after 0 minutes, and GitHub's API didn't answer", result.stdout)

    def test_with_a_folder_it_downloads_the_artifact(self):
        result, looks, files, tries = self.wait(artifacts(1), [[job("completed", "success")]], downloads=["ok"])
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((looks, tries, files), (1, 1, ["app-profiles.tgz"]))
        self.assertIn("downloaded into", result.stdout)

    def test_a_listed_artifact_that_doesnt_download_yet_is_tried_again(self):
        # Listed, then "Artifact not found" when fetched: the next look downloads it, into a folder emptied first
        result, looks, files, tries = self.wait(
            artifacts(1), [[job("completed", "success")]], downloads=[FAIL, "partial", "ok"]
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((looks, tries, files), (3, 3, ["app-profiles.tgz"]))
        self.assertIn("app-profiles is listed but didn't download", result.stderr)

    def test_a_download_that_never_works_fails_when_the_time_runs_out(self):
        result, _, _, tries = self.wait(artifacts(1), [[job("completed", "success")]], minutes="0", downloads=[FAIL])
        self.assertEqual(result.returncode, 1)
        self.assertEqual(tries, 1)
        self.assertIn("app-profiles is in the run but didn't download within 0 minutes", result.stdout)


if __name__ == "__main__":
    unittest.main()
