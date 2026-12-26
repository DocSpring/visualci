"""The GitHub Action's steps that sign in without a project token (clients/github-action/action.yml), run in bash as a
job runs them, against a stand-in for the CLI: a fork pull request's (sc-12111), where two suites in one job each get
their own challenge, build and token, and the run's OIDC ID token's (sc-12401)."""

import os
import pathlib
import subprocess
import tempfile
import textwrap
import unittest

import yaml

ACTION = pathlib.Path(__file__).resolve().parents[2] / "clients" / "github-action" / "action.yml"

# The CLI's fork calls as the server answers them: the first call writes the suite's challenge to --proof-file and
# prints its artifact; a call whose proof file holds another suite's challenge is refused (exit 3, as a 403 is); the
# second call writes the suite's token to --token-file, removes the spent proof and prints the build's id. Without
# --proof-file (signing in with the OIDC ID token), the one call writes the token and prints the id, or exits with
# OIDC_EXIT when it's set (5: no project is linked). Uploads and finalize log the token they were given.
FAKE_CLI = textwrap.dedent(
    """\
    #!/usr/bin/env bash
    set -eu
    proof= token= name=
    while [ $# -gt 0 ]; do
      case "$1" in
        --proof-file) proof=$2; shift ;;
        --token-file) token=$2; shift ;;
        --name) name=$2; shift ;;
        upload|finalize) echo "$1 $NAME ${VISUALCI_TOKEN:-}" >> "$CALLS"; exit 0 ;;
      esac
      shift
    done
    if [ -z "$proof" ]; then
      [ -z "${OIDC_EXIT:-}" ] || { echo "403: no VisualCI project is linked to someone/site" >&2; exit "$OIDC_EXIT"; }
      echo "oidc-token-$name" > "$token"
      echo "build-$name"
      exit 0
    fi
    if [ ! -f "$proof" ]; then
      echo "challenge-$name" > "$proof"
      echo "visualci-proof-$name"
      exit 0
    fi
    [ "$(cat "$proof")" = "challenge-$name" ] || { echo "403: another build's challenge" >&2; exit 3; }
    echo "token-$name" > "$token"
    rm -f "$proof"
    echo "build-$name"
    """
)


def steps():
    action = yaml.safe_load(ACTION.read_text())
    return {s.get("id") or s["name"]: s for s in action["runs"]["steps"]}


def run_step(step, env):
    """Run a step's script as GitHub would (bash, its env), and give its outputs."""
    output = pathlib.Path(env["RUNNER_TEMP"]) / "output"
    output.write_text("")
    subprocess.run(["bash", "-e", "-c", step["run"]], env={**env, "GITHUB_OUTPUT": str(output)}, check=True)
    return dict(line.split("=", 1) for line in output.read_text().splitlines() if "=" in line)


def fake_cli(tmp):
    """FAKE_CLI as `visualci` in a folder of its own: the folder, and the file it logs uploads and finalize to."""
    bin_dir = pathlib.Path(tmp) / "bin"
    bin_dir.mkdir()
    cli = bin_dir / "visualci"
    cli.write_text(FAKE_CLI)
    cli.chmod(0o755)
    return bin_dir, pathlib.Path(tmp) / "calls"


class TwoSuitesInOneJob(unittest.TestCase):
    def test_each_suite_has_its_own_challenge_build_and_token(self):
        s = steps()
        with tempfile.TemporaryDirectory() as tmp:
            bin_dir, calls = fake_cli(tmp)
            base = {
                "PATH": f"{bin_dir}:{os.environ['PATH']}",
                "RUNNER_TEMP": tmp,
                "CALLS": str(calls),
                "GITHUB_RUN_ID": "99",
                "GITHUB_RUN_ATTEMPT": "1",
                "VISUALCI_TOKEN": "",
                "FORK": "true",
                "JOBS": "1",
                "SPLIT": "false",
                "UPLOAD": "",
                "ALLOW_EMPTY": "true",
                "WAIT": "false",
            }
            for name in ["web", "docs/pdfs"]:
                env = {**base, "NAME": name}
                built = run_step(s["build"], env)
                self.assertIn("proof-artifact", built, name)
                env["TOKEN_DIR"] = built["token-dir"]
                self.assertTrue(pathlib.Path(env["TOKEN_DIR"], "proof.txt").is_file(), "the artifact's file")
                made = run_step(s["fork"], env)
                self.assertEqual(made["id"], f"build-{name}")
                run_step(s["Upload snapshots"], env)
                run_step(s["Finalize the build"], env)
            self.assertEqual(
                calls.read_text().splitlines(),
                [
                    "upload web token-web",
                    "finalize web token-web",
                    "upload docs/pdfs token-docs/pdfs",
                    "finalize docs/pdfs token-docs/pdfs",
                ],
            )



def token_step_env(tmp, **overrides):
    """The "Check the token" step's env for a push run in the repository itself, with no token."""
    env = {
        "PATH": os.environ["PATH"],
        "RUNNER_TEMP": tmp,
        "TOKEN": "",
        "EVENT": "push",
        "HEAD_REPO": "",
        "REPO": "acme/site",
        "ACTOR": "someone",
        "IS_FORK": "false",
        "PRIVATE": "true",
        "MODE": "hosted",
        "JOB_STATUS": "success",
        "ACTIONS_ID_TOKEN_REQUEST_URL": "https://runner.test/idtoken?api-version=2.0",
        "ACTIONS_ID_TOKEN_REQUEST_TOKEN": "runner-token",
    }
    env.update(overrides)
    return env


class OidcSignIn(unittest.TestCase):
    def test_a_job_with_id_token_write_signs_in_with_it(self):
        with tempfile.TemporaryDirectory() as tmp:
            for event in ["push", "pull_request", "merge_group", "workflow_dispatch", "schedule"]:
                answer = run_step(steps()["token"], token_step_env(tmp, EVENT=event, HEAD_REPO="acme/site"))
                self.assertEqual(answer, {"skipped": "false", "oidc": "true"}, event)

    def test_events_outsiders_can_start_never_use_it(self):
        with tempfile.TemporaryDirectory() as tmp:
            for event in ["issue_comment", "issues", "discussion", "watch", "fork", "release"]:
                with self.assertRaises(subprocess.CalledProcessError, msg=event):
                    run_step(steps()["token"], token_step_env(tmp, EVENT=event))

    def test_a_token_wins_and_forks_and_runs_with_secrets_never_use_it(self):
        s = steps()
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(run_step(s["token"], token_step_env(tmp, TOKEN="vci_x")), {"skipped": "false"})
            fork = token_step_env(tmp, EVENT="pull_request", HEAD_REPO="someone/site", PRIVATE="false")
            self.assertEqual(run_step(s["token"], fork), {"skipped": "false", "fork": "true"})
            for event in ["pull_request_target", "workflow_run"]:
                with self.assertRaises(subprocess.CalledProcessError, msg=event):
                    run_step(s["token"], token_step_env(tmp, EVENT=event))

    def test_without_either_the_step_fails_naming_both(self):
        s = steps()
        with tempfile.TemporaryDirectory() as tmp:
            env = token_step_env(tmp, ACTIONS_ID_TOKEN_REQUEST_URL="", ACTIONS_ID_TOKEN_REQUEST_TOKEN="")
            output = pathlib.Path(tmp) / "output"
            output.write_text("")
            run = subprocess.run(
                ["bash", "-e", "-c", s["token"]["run"]],
                env={**env, "GITHUB_OUTPUT": str(output)},
                capture_output=True,
                text=True,
            )
            self.assertEqual(run.returncode, 1)
            self.assertIn("id-token: write", run.stdout)
            self.assertIn("VISUALCI_TOKEN", run.stdout)

    def test_the_build_s_token_reaches_the_upload_and_finalize_steps(self):
        s = steps()
        with tempfile.TemporaryDirectory() as tmp:
            bin_dir, calls = fake_cli(tmp)
            env = {
                "PATH": f"{bin_dir}:{os.environ['PATH']}",
                "RUNNER_TEMP": tmp,
                "CALLS": str(calls),
                "GITHUB_RUN_ID": "99",
                "GITHUB_RUN_ATTEMPT": "1",
                "VISUALCI_TOKEN": "",
                "OIDC": "true",
                "NAME": "web",
                "UPLOAD": "",
                "ALLOW_EMPTY": "true",
                "WAIT": "false",
            }
            built = run_step(s["build"], env)
            self.assertEqual(built["id"], "build-web")
            env["TOKEN_DIR"] = built["token-dir"]
            run_step(s["Upload snapshots"], env)
            run_step(s["Finalize the build"], env)
            self.assertEqual(calls.read_text().splitlines(), ["upload web oidc-token-web", "finalize web oidc-token-web"])


if __name__ == "__main__":
    unittest.main()


class RepositoryGitHubCallsAFork(unittest.TestCase):
    """openhtmltopdf/openhtmltopdf is still a fork of danfickle/openhtmltopdf to GitHub, and has VisualCI set up: its
    runs sign in like any other repository's, and the server decides. Someone's own fork with nothing set up skips."""

    def test_its_own_runs_sign_in_with_the_id_token_on_every_event(self):
        with tempfile.TemporaryDirectory() as tmp:
            for event in ["push", "pull_request", "merge_group", "workflow_dispatch", "schedule"]:
                env = token_step_env(tmp, EVENT=event, HEAD_REPO="acme/site", IS_FORK="true", PRIVATE="false")
                self.assertEqual(run_step(steps()["token"], env), {"skipped": "false", "oidc": "true"}, event)

    def test_a_contributor_s_pull_request_takes_the_fork_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            env = token_step_env(tmp, EVENT="pull_request", HEAD_REPO="someone/site", IS_FORK="true", PRIVATE="false")
            self.assertEqual(run_step(steps()["token"], env), {"skipped": "false", "fork": "true"})
            private = {**env, "PRIVATE": "true"}
            self.assertEqual(run_step(steps()["token"], private), {"skipped": "true"}, "GitHub passes it no secrets")

    def test_without_an_id_token_a_run_in_a_fork_is_skipped(self):
        with tempfile.TemporaryDirectory() as tmp:
            for event in ["push", "pull_request_target", "workflow_run"]:
                env = token_step_env(
                    tmp, EVENT=event, IS_FORK="true", ACTIONS_ID_TOKEN_REQUEST_URL="", ACTIONS_ID_TOKEN_REQUEST_TOKEN=""
                )
                self.assertEqual(run_step(steps()["token"], env), {"skipped": "true"}, event)

    def build_env(self, tmp, bin_dir, **overrides):
        env = {
            "PATH": f"{bin_dir}:{os.environ['PATH']}",
            "RUNNER_TEMP": tmp,
            "GITHUB_RUN_ID": "99",
            "GITHUB_RUN_ATTEMPT": "1",
            "OIDC": "true",
            "NAME": "web",
            "OIDC_EXIT": "5",
        }
        env.update(overrides)
        return env

    def test_nothing_linked_skips_in_a_fork_and_fails_elsewhere(self):
        with tempfile.TemporaryDirectory() as tmp:
            bin_dir, _ = fake_cli(tmp)
            built = run_step(steps()["build"], self.build_env(tmp, bin_dir, IS_FORK="true"))
            self.assertEqual(built, {"skipped": "true"}, "no build id, so nothing is uploaded or finalized")
            for is_fork, code in [("false", "5"), ("true", "2")]:
                env = self.build_env(tmp, bin_dir, IS_FORK=is_fork, OIDC_EXIT=code)
                with self.assertRaises(subprocess.CalledProcessError, msg=f"fork {is_fork}, exit {code}") as failed:
                    run_step(steps()["build"], env)
                self.assertEqual(failed.exception.returncode, int(code))
            linked = run_step(steps()["build"], self.build_env(tmp, bin_dir, IS_FORK="true", OIDC_EXIT=""))
            self.assertEqual(linked["id"], "build-web")
