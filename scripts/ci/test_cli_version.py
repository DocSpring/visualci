"""Tests of scripts/ci/cli_version.sh, each in a throwaway repository with only the files it reads:
python3 -m unittest scripts/ci/test_cli_version.py"""

import os
import tomllib
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "cli_version.sh")


class Repo:
    """A repository at one workspace version, with the action's and the orb's defaults following it."""

    def __init__(self, path):
        self.path = path
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "test@example.com")
        self.git("config", "user.name", "test")
        self.git("config", "commit.gpgsign", "false")
        self.git("config", "tag.gpgsign", "false")
        self.cli = 0

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.path, check=True, capture_output=True, text=True).stdout.strip()

    def write(self, name, text):
        path = os.path.join(self.path, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(text)

    def commit(self, version, cli_change=False, message="change"):
        """Commit the workspace at `version`; `cli_change` edits the CLI's source too."""
        self.write("Cargo.toml", f'[workspace.package]\nversion = "{version}"\n')
        self.write("clients/github-action/action.yml", f'inputs:\n  version:\n    default: "{version}"\n')
        self.write("clients/circleci-orb/orb.yml", f'parameters:\n  version:\n    default: "{version}"\n')
        if cli_change or self.cli == 0:
            self.cli += 1
            self.write("crates/visualci-cli/src/main.rs", f"// {self.cli}\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)
        return self.git("rev-parse", "HEAD")

    def check(self, base):
        """Run the script as CI does, with `base` as BASE; its exit status and what it printed."""
        env = {**os.environ, "GITHUB_ACTIONS": "true", "BASE": base}
        r = subprocess.run(["sh", SCRIPT], cwd=self.path, env=env, capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr


class AgainstTheBase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Repo(self.tmp.name)
        self.repo.commit("0.2.46")
        self.repo.git("tag", "v0.2.46")

    def tearDown(self):
        self.tmp.cleanup()

    def test_a_cli_change_with_a_version_above_the_bases_passes(self):
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit("0.2.47", cli_change=True)
        status, out = self.repo.check(base)
        self.assertEqual(status, 0, out)

    def test_a_cli_change_at_the_bases_unreleased_version_passes(self):
        # Two queued changes that bump 0.2.46 to 0.2.47: the second, on top of the first (unreleased), ships in 0.2.47
        # with it. A release of 0.2.47 before the second merges fails release.yml's version job, never quietly.
        self.repo.commit("0.2.47", cli_change=True, message="the first change")
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit("0.2.47", cli_change=True, message="the second change")
        status, out = self.repo.check(base)
        self.assertEqual(status, 0, out)
        self.assertIn("ships in v0.2.47 with the base's own change", out)

    def test_a_cli_change_at_the_bases_released_version_fails(self):
        # #504 and #438: the first's 0.2.47 was released, and the second kept 0.2.47: its change would never ship.
        self.repo.commit("0.2.47", cli_change=True, message="the first change")
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.git("tag", "v0.2.47")
        self.repo.commit("0.2.47", cli_change=True, message="the second change")
        status, out = self.repo.check(base)
        self.assertEqual(status, 1, out)
        self.assertIn("isn't above the", out)
        self.assertIn("base's 0.2.47", out)

    def test_a_cli_change_below_the_bases_version_fails(self):
        self.repo.commit("0.2.48", cli_change=True)
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit("0.2.47", cli_change=True)
        status, out = self.repo.check(base)
        self.assertEqual(status, 1, out)

    def test_versions_compare_as_numbers_not_text(self):
        self.repo.commit("0.2.9", cli_change=True)
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit("0.2.10", cli_change=True)
        status, out = self.repo.check(base)
        self.assertEqual(status, 0, out)

    def test_a_core_change_counts_as_a_cli_change(self):
        self.repo.commit("0.2.47", cli_change=True)
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.git("tag", "v0.2.47")
        self.repo.write("crates/visualci-core/src/lib.rs", "// changed\n")
        self.repo.commit("0.2.47")
        status, out = self.repo.check(base)
        self.assertEqual(status, 1, out)
        self.assertIn("crates/visualci-core/src/lib.rs", out)

    def test_a_base_missing_from_the_clone_fails(self):
        self.repo.commit("0.2.47", cli_change=True)
        status, out = self.repo.check("1" * 40)
        self.assertEqual(status, 1, out)
        self.assertIn("isn't in this clone", out)

    def test_no_cli_change_needs_no_bump(self):
        self.repo.commit("0.2.47", cli_change=True)
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.write("README.md", "docs\n")
        self.repo.commit("0.2.47")
        status, out = self.repo.check(base)
        self.assertEqual(status, 0, out)

    def test_no_base_falls_back_to_the_release_tags(self):
        # A manual run: BASE empty. The unreleased 0.2.47 passes as before.
        self.repo.commit("0.2.47", cli_change=True)
        status, out = self.repo.check("")
        self.assertEqual(status, 0, out)
        self.assertIn("isn't released yet", out)

    def test_an_all_zeros_base_is_no_base(self):
        # A push that created the branch: github.event.before is all zeros.
        self.repo.commit("0.2.47", cli_change=True)
        status, out = self.repo.check("0" * 40)
        self.assertEqual(status, 0, out)


class AgainstTheTags(unittest.TestCase):
    """What the script checked before the base rule, unchanged."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Repo(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def test_a_cli_change_since_the_release_at_the_released_version_fails(self):
        self.repo.commit("0.2.47")
        self.repo.git("tag", "v0.2.47")
        self.repo.commit("0.2.47", cli_change=True)
        status, out = self.repo.check("")
        self.assertEqual(status, 1, out)
        self.assertIn("still 0.2.47", out)

    def test_a_stale_action_default_fails(self):
        self.repo.commit("0.2.47")
        self.repo.write("clients/github-action/action.yml", 'inputs:\n  version:\n    default: "0.2.46"\n')
        self.repo.git("commit", "-qam", "stale")
        status, out = self.repo.check("")
        self.assertEqual(status, 1, out)
        self.assertIn("github-action/action.yml's version default is 0.2.46", out)


if __name__ == "__main__":
    unittest.main()


class TheReleaseBump(unittest.TestCase):
    """scripts/release/bump.sh, which release.yml's bump job runs for a CLI change under a released version."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Repo(self.tmp.name)
        bump = os.path.join(os.path.dirname(SCRIPT), "..", "release", "bump.sh")
        os.makedirs(os.path.join(self.tmp.name, "scripts", "release"))
        with open(bump) as f, open(os.path.join(self.tmp.name, "scripts", "release", "bump.sh"), "w") as g:
            g.write(f.read())
        self.repo.write("Cargo.lock", 'name = "visualci-cli"\nversion = "0.2.47"\n\nname = "other"\nversion = "0.2.47"\n')
        self.repo.commit("0.2.47", cli_change=True)
        self.repo.git("tag", "v0.2.47")

    def tearDown(self):
        self.tmp.cleanup()

    def test_a_change_under_the_released_version_passes_once_bumped(self):
        base = self.repo.git("rev-parse", "HEAD")
        self.repo.commit("0.2.47", cli_change=True, message="the change that missed v0.2.47")
        self.assertEqual(self.repo.check(base)[0], 1)
        r = subprocess.run(["bash", "scripts/release/bump.sh", "0.2.48"], cwd=self.tmp.name, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        with open(os.path.join(self.tmp.name, "Cargo.lock")) as f:
            self.assertEqual(f.read(), 'name = "visualci-cli"\nversion = "0.2.48"\n\nname = "other"\nversion = "0.2.47"\n')
        self.repo.git("commit", "-q", "-am", "bump")
        status, out = self.repo.check(base)
        self.assertEqual(status, 0, out)


class TheCliCrates(unittest.TestCase):
    """cli_paths.txt names visualci-cli and every crate it's built from, through path dependencies."""

    def test_the_list_is_the_cli_and_its_path_dependencies(self):
        root = os.path.normpath(os.path.join(os.path.dirname(SCRIPT), "..", ".."))
        with open(os.path.join(root, "Cargo.toml"), "rb") as f:
            workspace = tomllib.load(f)["workspace"].get("dependencies", {})
        found, todo = set(), ["crates/visualci-cli"]
        while todo:
            crate = todo.pop()
            if crate in found:
                continue
            found.add(crate)
            with open(os.path.join(root, crate, "Cargo.toml"), "rb") as f:
                manifest = tomllib.load(f)
            tables = [manifest.get("dependencies", {}), manifest.get("build-dependencies", {})]
            tables += [t.get(k, {}) for t in manifest.get("target", {}).values() for k in ("dependencies", "build-dependencies")]
            for deps in tables:
                for name, spec in deps.items():
                    if isinstance(spec, dict) and spec.get("workspace"):
                        spec = workspace.get(name, {})
                    if isinstance(spec, dict) and "path" in spec:
                        base = root if spec is workspace.get(name) else os.path.join(root, crate)
                        todo.append(os.path.relpath(os.path.normpath(os.path.join(base, spec["path"])), root))
        with open(os.path.join(os.path.dirname(SCRIPT), "cli_paths.txt")) as f:
            listed = {line.strip() for line in f if line.strip() and not line.startswith("#")}
        self.assertEqual(listed, found)

    def test_a_snapshot_diff_change_counts_as_a_cli_change(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Repo(tmp)
            repo.commit("0.2.47", cli_change=True)
            base = repo.git("rev-parse", "HEAD")
            repo.git("tag", "v0.2.47")
            repo.write("crates/snapshot-diff/src/lib.rs", "// changed\n")
            repo.commit("0.2.47")
            status, out = repo.check(base)
            self.assertEqual(status, 1, out)
            self.assertIn("crates/snapshot-diff/src/lib.rs", out)
