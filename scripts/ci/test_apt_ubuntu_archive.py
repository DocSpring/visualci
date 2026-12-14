"""scripts/ci/apt_ubuntu_archive.sh: when apt can't find Playwright's packages (a runner image with no Ubuntu source),
Ubuntu's archive is added and apt's lists read again. Fake sudo, apt-get and apt-cache on PATH stand in for the
runner's: apt-cache finds the package once a source naming archive.ubuntu.com exists, or from the start."""

import os
import pathlib
import stat
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "apt_ubuntu_archive.sh"


def tool(bin_dir, name, body):
    path = bin_dir / name
    path.write_text("#!/usr/bin/env bash\n" + body)
    path.chmod(path.stat().st_mode | stat.S_IEXEC)


def run(listed_from_the_start=False, archive_works=True):
    """Run the script against fake apt tools: its exit status, output, and the source file it wrote (or None)."""
    with tempfile.TemporaryDirectory() as temp:
        root = pathlib.Path(temp)
        bin_dir, sources = root / "bin", root / "sources.list.d"
        bin_dir.mkdir()
        sources.mkdir()
        (root / "os-release").write_text("VERSION_CODENAME=resolute\n")
        if listed_from_the_start:
            (sources / "ubuntu.sources").write_text("URIs: mirror+file:/etc/apt/apt-mirrors.txt\n")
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
        }
        done = subprocess.run([str(SCRIPT)], env=env, capture_output=True, text=True)
        added = sources / "ubuntu-archive.sources"
        return done.returncode, done.stdout + done.stderr, added.read_text() if added.exists() else None


class AptUbuntuArchive(unittest.TestCase):
    def test_a_runner_that_finds_the_packages_is_left_alone(self):
        status, out, added = run(listed_from_the_start=True)
        self.assertEqual(status, 0, out)
        self.assertIsNone(added, "it added a source to a runner that needed none")

    def test_a_runner_without_ubuntus_archive_gets_it(self):
        status, out, added = run()
        self.assertEqual(status, 0, out)
        self.assertIn("adding Ubuntu's archive for resolute", out)
        self.assertIn("URIs: http://archive.ubuntu.com/ubuntu", added)
        self.assertIn("Suites: resolute resolute-updates resolute-security", added)
        self.assertIn("Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg", added)

    def test_it_fails_when_the_archive_doesnt_help(self):
        status, out, _ = run(archive_works=False)
        self.assertEqual(status, 1, out)
        self.assertIn("still can't find libnss3", out)


if __name__ == "__main__":
    unittest.main()
