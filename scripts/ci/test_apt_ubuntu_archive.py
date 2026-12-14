"""scripts/ci/apt_ubuntu_archive.sh: on GitHub's hosted runners, sources outside Ubuntu's archive are left out (one
answering 403 fails apt-get update); when apt can't find Playwright's packages (a runner image with no Ubuntu source),
Ubuntu's archive is added and apt's lists read again. Fake sudo, apt-get and apt-cache on PATH stand in for the
runner's: apt-cache finds the package once a source naming archive.ubuntu.com exists, or from the start. Every apt use
in the workflows goes through the script."""

import os
import pathlib
import re
import stat
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "apt_ubuntu_archive.sh"
GITHUB = SCRIPT.parents[2] / ".github"
MICROSOFT = "Types: deb\nURIs: https://packages.microsoft.com/ubuntu/26.04/prod\nSuites: resolute\n"
GH_CLI = "deb [arch=amd64] https://cli.github.com/packages stable main\n"
PORTS = "Types: deb\nURIs: http://ports.ubuntu.com/ubuntu-ports\nSuites: resolute\n"


def tool(bin_dir, name, body):
    path = bin_dir / name
    path.write_text("#!/usr/bin/env bash\n" + body)
    path.chmod(path.stat().st_mode | stat.S_IEXEC)


def run(listed_from_the_start=False, archive_works=True, others=None, hosted=True):
    """Run the script against fake apt tools: its exit status, output, the source file it wrote (or None), and the
    sources left afterwards. `others` are extra source files, by name."""
    with tempfile.TemporaryDirectory() as temp:
        root = pathlib.Path(temp)
        bin_dir, sources = root / "bin", root / "sources.list.d"
        bin_dir.mkdir()
        sources.mkdir()
        (root / "os-release").write_text("VERSION_CODENAME=resolute\n")
        if listed_from_the_start:
            (sources / "ubuntu.sources").write_text("URIs: mirror+file:/etc/apt/apt-mirrors.txt\n")
        for name, text in (others or {}).items():
            (sources / name).write_text(text)
        tool(bin_dir, "sudo", 'exec "$@"\n')
        tool(bin_dir, "apt-get", "exit 0\n")
        ok = "true" if archive_works else "false"
        tool(
            bin_dir,
            "apt-cache",
            f'if grep -qsE "archive.ubuntu.com|apt-mirrors" "$APT_SOURCES_DIR"/* && {ok} || [ -f "$APT_SOURCES_DIR/ubuntu.sources" ]; then\n'
            '  printf "libnss3:\\n  Installed: (none)\\n  Candidate: 2:3.117-1\\n"\n'
            "else\n"
            '  printf "libnss3:\\n  Installed: (none)\\n  Candidate: (none)\\n"\n'
            "fi\n",
        )
        env = {
            **os.environ,
            "PATH": f"{bin_dir}:{os.environ['PATH']}",
            "APT_SOURCES_DIR": str(sources),
            "OS_RELEASE": str(root / "os-release"),
            "RUNNER_ENVIRONMENT": "github-hosted" if hosted else "self-hosted",
        }
        done = subprocess.run([str(SCRIPT)], env=env, capture_output=True, text=True)
        added = sources / "ubuntu-archive.sources"
        left = sorted(f.name for f in sources.iterdir())
        return done.returncode, done.stdout + done.stderr, added.read_text() if added.exists() else None, left


class AptUbuntuArchive(unittest.TestCase):
    def test_a_runner_that_finds_the_packages_is_left_alone(self):
        status, out, added, _ = run(listed_from_the_start=True)
        self.assertEqual(status, 0, out)
        self.assertIsNone(added, "it added a source to a runner that needed none")

    def test_a_runner_without_ubuntus_archive_gets_it(self):
        status, out, added, _ = run()
        self.assertEqual(status, 0, out)
        self.assertIn("adding Ubuntu's archive for resolute", out)
        self.assertIn("URIs: http://archive.ubuntu.com/ubuntu", added)
        self.assertIn("Suites: resolute resolute-updates resolute-security", added)
        self.assertIn("Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg", added)

    def test_it_fails_when_the_archive_doesnt_help(self):
        status, out, _, _ = run(archive_works=False)
        self.assertEqual(status, 1, out)
        self.assertIn("still can't find libnss3", out)


    def test_a_hosted_runner_leaves_out_sources_outside_ubuntus_archive(self):
        others = {"microsoft-prod.sources": MICROSOFT, "github-cli.list": GH_CLI, "ports.sources": PORTS}
        status, out, added, left = run(listed_from_the_start=True, others=others)
        self.assertEqual(status, 0, out)
        self.assertEqual(left, ["ports.sources", "ubuntu.sources"], out)
        self.assertIn("leaving out", out)
        self.assertIsNone(added)

    def test_a_self_hosted_runners_sources_are_left_alone(self):
        others = {"microsoft-prod.sources": MICROSOFT}
        status, out, _, left = run(listed_from_the_start=True, others=others, hosted=False)
        self.assertEqual(status, 0, out)
        self.assertEqual(left, ["microsoft-prod.sources", "ubuntu.sources"], out)


class EveryAptUse(unittest.TestCase):
    def test_every_workflow_that_uses_apt_runs_the_script_first(self):
        """apt-get update runs only in the script, and a job (or an action) that installs with apt runs it first."""
        for path in sorted(GITHUB.rglob("*.yml")):
            ran = False
            for n, line in enumerate(path.read_text().splitlines(), 1):
                code = line.split("#", 1)[0] if line.lstrip().startswith("#") else line
                if re.match(r"^  [A-Za-z0-9_-]+:\s*$", line) and path.parent.name == "workflows":
                    ran = False  # a new job: a fresh runner
                self.assertNotIn("apt-get update", code, f"{path}:{n}: run scripts/ci/apt_ubuntu_archive.sh instead")
                use = re.search(r"apt-get install|playwright install --with-deps", code)
                if use:
                    ran = ran or "apt_ubuntu_archive.sh" in code[: use.start()]
                    self.assertTrue(ran, f"{path}:{n}: apt is used before scripts/ci/apt_ubuntu_archive.sh")
                ran = ran or "apt_ubuntu_archive.sh" in code


if __name__ == "__main__":
    unittest.main()
