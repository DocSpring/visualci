"""Tests for main-conflicts.sh, the pre-push warning: python3 -m unittest scripts/agents/test_main_conflicts.py

Runs the real script in a clone of a local origin.
"""

import os
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "main-conflicts.sh")


def git(cwd, *args):
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout


def commit(cwd, path, text, message):
    with open(os.path.join(cwd, path), "w") as f:
        f.write(text)
    git(cwd, "add", path)
    git(cwd, "commit", "-qm", message)


class MainConflicts(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.TemporaryDirectory()
        self.addCleanup(self.work.cleanup)
        root = self.work.name
        self.origin = os.path.join(root, "origin.git")
        seed = os.path.join(root, "seed")
        self.clone = os.path.join(root, "clone")
        env = {"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t"}
        os.environ.update(env)
        git(root, "init", "-q", "--bare", "-b", "main", self.origin)
        git(root, "init", "-q", "-b", "main", seed)
        commit(seed, "a.txt", "one\n", "first")
        commit(seed, "b.txt", "b\n", "second")
        git(seed, "push", "-q", self.origin, "main")
        git(root, "clone", "-q", self.origin, self.clone)
        self.seed = seed

    def run_script(self):
        return subprocess.run([SCRIPT], cwd=self.clone, capture_output=True, text=True, timeout=30)

    def test_a_branch_that_merges_cleanly_says_nothing(self):
        git(self.clone, "checkout", "-qb", "feature")
        commit(self.clone, "c.txt", "c\n", "feature")
        commit(self.seed, "b.txt", "b, on main\n", "main moves on")
        git(self.seed, "push", "-q", self.origin, "main")
        result = self.run_script()
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stderr, "")

    def test_a_conflicting_branch_warns_and_names_the_files(self):
        git(self.clone, "checkout", "-qb", "feature")
        commit(self.clone, "a.txt", "one, on the branch\n", "feature")
        commit(self.seed, "a.txt", "one, on main\n", "main changes the same line")
        git(self.seed, "push", "-q", self.origin, "main")
        result = self.run_script()
        self.assertEqual(result.returncode, 0, "it only warns")
        self.assertIn("feature conflicts with main, so GitHub won't run CI", result.stderr)
        self.assertIn("Conflicted: a.txt", result.stderr)
        self.assertNotIn("b.txt", result.stderr)

    def test_main_itself_is_not_checked(self):
        commit(self.clone, "a.txt", "one, here\n", "local main")
        commit(self.seed, "a.txt", "one, there\n", "origin main")
        git(self.seed, "push", "-q", self.origin, "main")
        result = self.run_script()
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stderr, "")

    def test_an_origin_it_cant_reach_says_so_and_passes(self):
        git(self.clone, "checkout", "-qb", "feature")
        git(self.clone, "remote", "set-url", "origin", os.path.join(self.work.name, "missing.git"))
        result = self.run_script()
        self.assertEqual(result.returncode, 0)
        self.assertIn("couldn't fetch origin/main", result.stderr)


if __name__ == "__main__":
    unittest.main()
