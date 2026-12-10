"""The GitHub Action's fork pull request steps (clients/github-action/action.yml, sc-12111), run in bash as a job runs
them, against a stand-in for the CLI: two suites in one job each get their own challenge, build and token."""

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
# second call writes the suite's token to --token-file, removes the spent proof and prints the build's id. Uploads
# and finalize log the token they were given.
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


class TwoSuitesInOneJob(unittest.TestCase):
    def test_each_suite_has_its_own_challenge_build_and_token(self):
        s = steps()
        with tempfile.TemporaryDirectory() as tmp:
            bin_dir = pathlib.Path(tmp) / "bin"
            bin_dir.mkdir()
            cli = bin_dir / "visualci"
            cli.write_text(FAKE_CLI)
            cli.chmod(0o755)
            calls = pathlib.Path(tmp) / "calls"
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
                env["FORK_DIR"] = built["fork-dir"]
                self.assertTrue(pathlib.Path(env["FORK_DIR"], "proof.txt").is_file(), "the artifact's file")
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


if __name__ == "__main__":
    unittest.main()
