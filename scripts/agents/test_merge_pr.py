"""Tests for merge-pr.sh's hold on a PR: python3 -m unittest scripts/agents/test_merge_pr.py

Runs the real script against a local origin, with stub `gh` and `fleetlayer` commands on PATH: `fleetlayer lease run`
just runs its command, and the VisualCI check stays in progress, so a run holds the lock until it's told otherwise.
"""

import json
import os
import signal
import stat
import subprocess
import tempfile
import time
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "merge-pr.sh")
PR = "7"
# How long a holder may take to say it holds the PR (or a run of the script to finish, which runs the same cargo
# check) before the test calls it hung: slow CI runners need more than a
# laptop, so this is generous; the wait ends as soon as the line or an exit comes.
HOLDER_HANG_SECONDS = 180

FLEETLAYER = """#!/usr/bin/env bash
if [ "$1" = me ]; then
  # Like the real one: outside a session it answers with the caller "-". Asked again (from inside the lease), it
  # names another session, so a test sees which answer the held run used.
  a="visualci ci@n"
  [ -f "$HOME/no-session" ] && a="-@n"
  [ -f "$HOME/asked" ] && a="later@n"
  touch "$HOME/asked"
  printf '{\\n  "node": "n",\\n  "address": "%s",\\n  "me": {\\n    "address": "%s"\\n  }\\n}\\n' "$a" "$a"
  exit 0
fi
if [ "$1" = subscribe ]; then
  printf '[%s]' "$@" >> "$HOME/subscriptions"; echo >> "$HOME/subscriptions"
  [ -f "$HOME/no-subscribe" ] && exit 1
  exit 0
fi
if [ "$1 $2" = "lease run" ]; then
  while [ "$1" != "--" ]; do shift; done
  shift
  exec "$@"
fi
exit 0
"""

GH = """#!/usr/bin/env bash
case "$*" in
  *headRefName\\ *|*headRefName) echo feat ;;
  api\\ *) if [ -f "$HOME/check-runs.json" ]; then
      # The real jq filter, over the commit's check runs; waiting-reads counts down the reads that still lag
      q=; for a; do [ "$prev" = -q ] && q=$a; prev=$a; done
      n=$(cat "$HOME/waiting-reads" 2>/dev/null || echo 0)
      if [ "$n" -gt 0 ]; then echo $((n - 1)) > "$HOME/waiting-reads"; f=check-runs-waiting.json; else f=check-runs.json; fi
      jq -r "$q" "$HOME/$f"
    elif [ -f "$HOME/waiting" ]; then
      printf 'VisualCI\\tin_progress\\t\\t2 snapshots changed, waiting for review\\thttps://app.visualci.com/o/p/builds/9\\n'
    else
      printf 'VisualCI\\tin_progress\\t\\t\\thttps://app.visualci.com/o/p/builds/9\\n'
    fi ;;
  *) echo "BLOCKED 0000" ;;
esac
"""


class HoldingAPullRequest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = self.tmp.name
        bin_dir = os.path.join(root, "bin")
        os.mkdir(bin_dir)
        for name, body in (("fleetlayer", FLEETLAYER), ("gh", GH)):
            path = os.path.join(bin_dir, name)
            with open(path, "w") as f:
                f.write(body)
            os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)
        self.env = {
            **os.environ,
            "PATH": f"{bin_dir}:{os.environ['PATH']}",
            "HOME": root,
            "XDG_RUNTIME_DIR": os.path.join(root, "run"),
            "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_AUTHOR_NAME": "t",
            "GIT_AUTHOR_EMAIL": "t@example.com",
            "GIT_COMMITTER_NAME": "t",
            "GIT_COMMITTER_EMAIL": "t@example.com",
        }
        origin = os.path.join(root, "origin.git")
        self.work = os.path.join(root, "work")
        subprocess.run(["git", "init", "-q", "--bare", "-b", "main", origin], check=True, env=self.env)
        subprocess.run(["git", "clone", "-q", origin, self.work], check=True, env=self.env, capture_output=True)
        for args in (
            ["commit", "-q", "--allow-empty", "-m", "main"],
            ["push", "-q", "origin", "HEAD:main"],
            ["checkout", "-q", "-b", "feat"],
            ["commit", "-q", "--allow-empty", "-m", "feat"],
            ["push", "-q", "-u", "origin", "feat"],
        ):
            subprocess.run(["git", *args], cwd=self.work, check=True, env=self.env, capture_output=True)
        self.fifo = os.path.join(root, "run", "visualci-merge-pr", f"{PR}.fifo")
        self.holders = []

    def tearDown(self):
        for p in self.holders:
            if p.poll() is None:
                p.kill()
                p.wait()
        self.tmp.cleanup()

    def run_script(self, *args):
        return subprocess.run(
            [SCRIPT, PR, *args], cwd=self.work, env=self.env, capture_output=True, text=True,
            timeout=HOLDER_HANG_SECONDS,
        )

    def start_holder(self):
        # The holder writes through a handle of its own, opened for appending, and the log is read through another:
        # with one shared handle, seeking it back to read moved the holder's write position too, so its next line
        # overwrote the start of the log (a flake: "… lock files of run N", "…t counted as stale").
        path = os.path.join(self.tmp.name, f"holder{len(self.holders)}.log")
        with open(path, "a") as log:
            p = subprocess.Popen(
                [SCRIPT, PR], cwd=self.work, env=self.env, stdout=log, stderr=subprocess.STDOUT, text=True
            )
        self.holders.append(p)
        # Wait for the holder's own signal, its "when CI completes, run" line, or its exit. A short deadline flaked on
        # slow CI runners (a cold cargo took longer than the 20 seconds allowed); this one only catches a hang.
        deadline = time.monotonic() + HOLDER_HANG_SECONDS
        while time.monotonic() < deadline:
            with open(path) as log:
                self.output = log.read()
            if "when CI completes, run" in self.output:
                return p
            self.assertIsNone(p.poll(), f"the holder exited early: {self.output}")
            time.sleep(0.1)
        self.fail(f"the holder hung: no line saying it holds the PR in {HOLDER_HANG_SECONDS} seconds: {self.output}")

    def leave_lock_files(self, pid):
        os.makedirs(os.path.dirname(self.fifo))
        os.mkfifo(self.fifo)
        with open(self.fifo[: -len(".fifo")] + ".pid", "w") as f:
            f.write(f"{pid}\n")

    def test_a_second_run_for_a_held_pr_refuses_and_leaves_the_holder_reachable(self):
        holder = self.start_holder()
        second = self.run_script()
        self.assertEqual(second.returncode, 1, second.stdout + second.stderr)
        self.assertIn("already held here", second.stdout)
        self.assertTrue(os.path.exists(self.fifo), "the second run's exit removed the holder's fifo")
        released = self.run_script("--release")
        self.assertIn("released", released.stdout)
        self.assertEqual(holder.wait(timeout=30), 3)
        self.assertFalse(os.path.exists(self.fifo), "a holder removes its own fifo when it ends")

    def test_a_holder_ending_leaves_a_fifo_another_run_made_in_its_place(self):
        holder = self.start_holder()
        os.remove(self.fifo)
        os.mkfifo(self.fifo)
        replacement = os.stat(self.fifo).st_ino
        holder.send_signal(signal.SIGTERM)
        holder.wait(timeout=30)
        self.assertTrue(os.path.exists(self.fifo), "the old holder removed a fifo that wasn't its own")
        self.assertEqual(os.stat(self.fifo).st_ino, replacement)

    def test_a_dead_holders_leftover_lock_files_are_cleared_with_a_log_line(self):
        dead = subprocess.Popen(["true"])
        dead.wait()
        self.leave_lock_files(dead.pid)
        self.start_holder()
        self.assertIn(f"removing the leftover lock files of run {dead.pid}", self.output)
        self.assertIn("released", self.run_script("--release").stdout)

    def test_a_leftover_pid_now_used_by_another_process_doesnt_count_as_a_holder(self):
        other = subprocess.Popen(["sleep", "60"])
        self.addCleanup(other.wait)
        self.addCleanup(other.kill)
        self.leave_lock_files(other.pid)
        self.start_holder()
        self.assertIn(f"removing the leftover lock files of run {other.pid}", self.output)
        self.assertIn("released", self.run_script("--release").stdout)

    def test_the_holder_subscribes_the_session_that_started_it(self):
        self.start_holder()
        with open(os.path.join(self.tmp.name, "subscriptions")) as f:
            self.assertIn("[--target][visualci ci@n]", f.read())
        self.assertIn("released", self.run_script("--release").stdout)

    def test_a_run_that_cant_tell_its_session_doesnt_queue(self):
        open(os.path.join(self.tmp.name, "no-session"), "w").close()
        run = self.run_script()
        self.assertEqual(run.returncode, 1, run.stdout + run.stderr)
        self.assertIn("can't tell which Fleetlayer session", run.stdout)
        self.assertFalse(os.path.exists(self.fifo), "it took the lock anyway")

    def test_a_failed_subscribe_gives_the_lock_back_before_pushing(self):
        # main moves on, so a run that went ahead would rebase feat and push it
        for args in (
            ["checkout", "-q", "main"],
            ["commit", "-q", "--allow-empty", "-m", "main moves"],
            ["push", "-q", "origin", "HEAD:main"],
            ["checkout", "-q", "feat"],
        ):
            subprocess.run(["git", *args], cwd=self.work, check=True, env=self.env, capture_output=True)
        before = self.origin_head("feat")
        open(os.path.join(self.tmp.name, "no-subscribe"), "w").close()
        run = self.run_script()
        self.assertEqual(run.returncode, 1, run.stdout + run.stderr)
        self.assertIn("couldn't subscribe visualci ci@n", run.stdout)
        self.assertEqual(self.origin_head("feat"), before, "it pushed anyway")

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.work, check=True, env=self.env, capture_output=True)

    def cargo_pr(self, lock_too=False, extra=""):
        """main has a crate with its Cargo.lock; feat bumps the crate's version (and the lockfile when lock_too) and adds
        `extra` to its manifest; then main moves on, so the run rebases feat"""
        # The real cargo, from the real home (the stubs' HOME has no toolchain)
        home = os.path.expanduser("~")
        self.env.setdefault("RUSTUP_HOME", os.path.join(home, ".rustup"))
        self.env.setdefault("CARGO_HOME", os.path.join(home, ".cargo"))
        self.env["CARGO_NET_OFFLINE"] = "true"
        manifest = os.path.join(self.work, "Cargo.toml")
        os.makedirs(os.path.join(self.work, "src"))
        open(os.path.join(self.work, "src", "lib.rs"), "w").close()
        with open(manifest, "w") as f:
            f.write('[package]\nname = "a"\nversion = "0.1.0"\nedition = "2021"\n')
        cargo = ["cargo", "generate-lockfile", "--offline", "--manifest-path", manifest]
        subprocess.run(cargo, check=True, env=self.env, capture_output=True)
        self.git("checkout", "-q", "main")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "a crate")
        self.git("push", "-q", "origin", "HEAD:main")
        self.git("checkout", "-q", "-B", "feat")
        with open(manifest, "w") as f:
            f.write('[package]\nname = "a"\nversion = "0.2.0"\nedition = "2021"\n' + extra)
        if lock_too:
            subprocess.run(cargo, check=True, env=self.env, capture_output=True)
        self.git("commit", "-q", "-am", "0.2.0")
        self.git("push", "-q", "-f", "origin", "feat")
        self.git("checkout", "-q", "main")
        self.git("commit", "-q", "--allow-empty", "-m", "main moves")
        self.git("push", "-q", "origin", "HEAD:main")
        self.git("checkout", "-q", "feat")

    def test_a_lockfile_stale_after_the_rebase_gives_the_lock_back_before_pushing(self):
        self.cargo_pr(lock_too=False)
        before = self.origin_head("feat")
        run = self.run_script()
        self.assertEqual(run.returncode, 1, run.stdout + run.stderr)
        self.assertIn("main, Cargo.lock no longer matches its manifests", run.stdout)
        self.assertEqual(self.origin_head("feat"), before, "it pushed anyway")
        head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=self.work, env=self.env, capture_output=True, text=True)
        self.assertEqual(head.stdout.strip(), before, "it left the checkout rebased")

    def test_a_lockfile_that_still_matches_is_pushed(self):
        self.cargo_pr(lock_too=True)
        before = self.origin_head("feat")
        self.start_holder()
        self.assertIn("rebased onto main and pushed", self.output)
        self.assertNotEqual(self.origin_head("feat"), before)

    def test_a_lockfile_cargo_cant_check_isnt_called_stale(self):
        # Offline, cargo can't resolve the new dependency: that's no reason to hold the PR back (CI still checks it)
        self.cargo_pr(extra='[dependencies]\nnot-a-crate-in-the-cache = "1"\n')
        self.start_holder()
        self.assertIn("couldn't check Cargo.lock (not counted as stale)", self.output)
        self.assertIn("rebased onto main and pushed", self.output)

    def origin_head(self, branch):
        return subprocess.run(
            ["git", "ls-remote", "origin", f"refs/heads/{branch}"], cwd=self.work, env=self.env,
            capture_output=True, text=True, check=True,
        ).stdout.split()[0]

    def build_waits_for_review(self):
        open(os.path.join(self.tmp.name, "waiting"), "w").close()

    def test_a_pr_whose_build_waits_for_review_isnt_queued(self):
        self.build_waits_for_review()
        run = self.run_script()
        self.assertEqual(run.returncode, 4, run.stdout + run.stderr)
        self.assertIn("not queueing for the lock", run.stdout)
        self.assertIn("https://app.visualci.com/o/p/builds/9", run.stdout)
        self.assertFalse(os.path.exists(self.fifo), "it took the lock anyway")

    def check_runs(self, name, runs):
        with open(os.path.join(self.tmp.name, name), "w") as f:
            json.dump({"check_runs": runs}, f)

    @staticmethod
    def check_run(id, title, build):
        # Still in progress, as in GH above: the holder keeps holding rather than merging at once
        return {"id": id, "name": "VisualCI", "status": "in_progress", "conclusion": None, "output": {"title": title},
                "details_url": f"https://app.visualci.com/o/p/builds/{build}"}

    def test_a_just_approved_build_is_seen_once_githubs_check_catches_up(self):
        # The approval happened; GitHub's check says "waiting" for two more reads (sc-11138)
        self.env["MERGE_PR_RECHECK"] = "0"
        self.check_runs("check-runs.json", [self.check_run(2, "2 snapshots approved", 9)])
        self.check_runs("check-runs-waiting.json", [self.check_run(2, "2 snapshots changed, waiting for review", 9)])
        with open(os.path.join(self.tmp.name, "waiting-reads"), "w") as f:
            f.write("2")
        holder = self.start_holder()
        self.assertNotIn("not queueing", self.output)
        self.assertIsNone(holder.poll())

    def test_a_build_still_waiting_after_the_wait_isnt_queued(self):
        self.env["MERGE_PR_RECHECK"] = "1"
        self.env["MERGE_PR_REVIEW_WAIT"] = "2"
        self.check_runs("check-runs.json", [self.check_run(2, "2 snapshots changed, waiting for review", 9)])
        run = self.run_script()
        self.assertEqual(run.returncode, 4, run.stdout + run.stderr)
        self.assertIn("builds/9", run.stdout)

    def test_go_waits_for_a_just_approved_builds_check_to_catch_up(self):
        self.env["MERGE_PR_RECHECK"] = "0"
        self.check_runs("check-runs.json", [self.check_run(2, "2 snapshots approved", 9)])
        self.check_runs("check-runs-waiting.json", [self.check_run(2, "2 snapshots changed, waiting for review", 9)])
        holder = self.start_holder()
        with open(os.path.join(self.tmp.name, "waiting-reads"), "w") as f:
            f.write("2")
        go = self.run_script("--go")
        self.assertNotIn("giving the lock back", go.stdout)
        self.assertIn("still holding", go.stdout)
        self.assertIsNone(holder.poll())

    def test_an_older_run_of_the_check_doesnt_count(self):
        # Re-run on the same commit: the older run's build waits for review, the newer one's is approved (sc-11138)
        self.check_runs("check-runs.json", [
            self.check_run(1, "2 snapshots changed, waiting for review", 8),
            self.check_run(2, "2 snapshots approved", 9),
        ])
        holder = self.start_holder()
        self.assertNotIn("builds/8", self.output)
        self.assertIsNone(holder.poll())

    def test_go_gives_the_lock_back_when_a_build_waits_for_review(self):
        self.env["MERGE_PR_RECHECK"] = "0"
        holder = self.start_holder()
        self.build_waits_for_review()
        go = self.run_script("--go")
        self.assertIn("giving the lock back", go.stdout)
        self.assertIn("https://app.visualci.com/o/p/builds/9", go.stdout)
        self.assertIn("again to requeue", go.stdout)
        self.assertEqual(holder.wait(timeout=30), 4)


if __name__ == "__main__":
    unittest.main()
