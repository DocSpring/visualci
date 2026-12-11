"""install.sh (frontend/public/install.sh), run against a release it reads from a file:// URL, as CI's action-os job
does: where it installs, what it says when it replaces a visualci or can't write to the folder, the PATH hint, and
that a download whose checksum doesn't match is still refused (a stranger's run-through of Local VisualCI, Dec 2026)."""

import hashlib
import io
import os
import pathlib
import platform
import subprocess
import tarfile
import tempfile
import unittest

INSTALL = pathlib.Path(__file__).resolve().parents[2] / "frontend" / "public" / "install.sh"

TARGETS = {
    ("Linux", "x86_64"): "x86_64-unknown-linux-musl",
    ("Linux", "aarch64"): "aarch64-unknown-linux-musl",
    ("Linux", "arm64"): "aarch64-unknown-linux-musl",
    ("Darwin", "arm64"): "aarch64-apple-darwin",
    ("Darwin", "x86_64"): "x86_64-apple-darwin",
}


def fake_cli(version):
    return f"#!/bin/sh\necho 'visualci {version}'\n"


class InstallSh(unittest.TestCase):
    def setUp(self):
        key = (platform.system(), platform.machine())
        if key not in TARGETS:
            self.fail(f"install.sh's tests need Linux or macOS; this is {key}")
        if os.geteuid() == 0:
            self.fail("install.sh's tests can't make a folder root can't write to: run them as another user")
        self.temp = pathlib.Path(tempfile.mkdtemp())
        # Cleanups run last first: make the locked folder writable, then remove everything
        self.addCleanup(subprocess.run, ["rm", "-rf", str(self.temp)])
        self.addCleanup(subprocess.run, ["chmod", "-R", "u+w", str(self.temp)])
        self.releases = self.temp / "releases"
        self.releases.mkdir()
        target = TARGETS[key]
        self.archive = f"visualci-{target}.tar.gz"
        data = fake_cli("9.9.9").encode()
        buffer = io.BytesIO()
        with tarfile.open(fileobj=buffer, mode="w:gz") as tar:
            info = tarfile.TarInfo(f"visualci-{target}/visualci")
            info.size, info.mode = len(data), 0o755
            tar.addfile(info, io.BytesIO(data))
        (self.releases / self.archive).write_bytes(buffer.getvalue())
        digest = hashlib.sha256(buffer.getvalue()).hexdigest()
        (self.releases / f"{self.archive}.sha256").write_text(f"{digest}  {self.archive}\n")

    def install(self, folder, path=None):
        env = {
            "PATH": path or os.environ["PATH"],
            "HOME": str(self.temp),
            "VISUALCI_RELEASES_URL": f"file://{self.releases}",
            "VISUALCI_INSTALL_DIR": str(folder),
        }
        return subprocess.run(["sh", str(INSTALL)], env=env, capture_output=True, text=True, timeout=120)

    def test_installs_in_a_new_folder_and_says_it_isnt_on_the_path(self):
        folder = self.temp / "home" / ".local" / "bin"
        done = self.install(folder)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(done.stdout.strip(), "visualci 9.9.9")
        self.assertIn(f"installed in {folder}/visualci", done.stderr)
        self.assertIn(f"{folder} isn't on your PATH", done.stderr)
        self.assertNotIn("replacing", done.stderr)

    def test_says_which_version_it_replaces(self):
        folder = self.temp / "bin"
        folder.mkdir()
        (folder / "visualci").write_text(fake_cli("0.1.0"))
        (folder / "visualci").chmod(0o755)
        done = self.install(folder, path=f"{folder}:{os.environ['PATH']}")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn(f"replacing visualci 0.1.0 in {folder}/visualci", done.stderr)
        self.assertEqual(subprocess.run([folder / "visualci"], capture_output=True, text=True).stdout, "visualci 9.9.9\n")
        self.assertNotIn("PATH", done.stderr, "the folder is on the PATH, with no other visualci before it")

    def test_a_folder_it_cant_write_to_says_what_to_do_instead(self):
        locked = self.temp / "locked"
        locked.mkdir()
        locked.chmod(0o555)
        done = self.install(locked / "bin")
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertIn(f"can't write to {locked}", done.stderr)
        self.assertIn("VISUALCI_INSTALL_DIR=$HOME/.local/bin sh", done.stderr)
        self.assertIn("| sudo sh", done.stderr)
        self.assertFalse((locked / "bin").exists())

    def test_a_download_that_doesnt_match_its_checksum_is_refused(self):
        (self.releases / f"{self.archive}.sha256").write_text(f"{'0' * 64}  {self.archive}\n")
        folder = self.temp / "bin"
        done = self.install(folder)
        self.assertNotEqual(done.returncode, 0, done.stderr)
        self.assertFalse((folder / "visualci").exists())


if __name__ == "__main__":
    unittest.main()
