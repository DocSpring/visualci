"""Tests of scripts/ci/unpack_visual.sh: python3 -m unittest scripts/ci/test_unpack_visual.py"""

import os
import subprocess
import tarfile
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "unpack_visual.sh")


class UnpackVisual(unittest.TestCase):
    def run_with(self, capture, gallery):
        """Each half a list of paths; returns the result and the files unpacked."""
        with tempfile.TemporaryDirectory() as work:
            for name, paths in (("capture", capture), ("gallery", gallery)):
                source = os.path.join(work, "src-" + name)
                with tarfile.open(os.path.join(work, name + ".tgz"), "w:gz") as tar:
                    for path in paths:
                        full = os.path.join(source, path)
                        os.makedirs(os.path.dirname(full), exist_ok=True)
                        with open(full, "w") as f:
                            f.write(name)
                    if paths:
                        tar.add(os.path.join(source, "tmp"), arcname="tmp")
            out = os.path.join(work, "out")
            os.makedirs(out)
            result = subprocess.run([SCRIPT, "../capture.tgz", "../gallery.tgz"], cwd=out, capture_output=True, text=True)
            unpacked = sorted(os.path.relpath(os.path.join(d, f), out) for d, _, fs in os.walk(out) for f in fs)
            return result, unpacked

    def test_two_halves_unpack_into_one_tree(self):
        result, unpacked = self.run_with(
            ["tmp/visual/screenshots/home/1440-light.png", "tmp/visualci"],
            ["tmp/visual/screenshots/gallery/grid/1440-light.png", "tmp/visual/x/__snapshots__/a.snap"],
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(len(unpacked), 4)

    def test_a_file_in_both_halves_fails_and_unpacks_nothing(self):
        same = "tmp/visual/screenshots/gallery/grid/1440-light.png"
        result, unpacked = self.run_with(["tmp/visual/screenshots/home/1440-light.png", same], [same])
        self.assertEqual(result.returncode, 1)
        self.assertIn(same, result.stdout)
        self.assertEqual(unpacked, [])

    def test_a_half_without_screenshots_fails(self):
        result, unpacked = self.run_with(["tmp/visual/screenshots/home/1440-light.png"], ["tmp/visual/other.txt"])
        self.assertEqual(result.returncode, 1)
        self.assertIn("No gallery screenshots", result.stdout)
        self.assertEqual(unpacked, [])

    def test_an_empty_half_fails(self):
        result, _ = self.run_with([], ["tmp/visual/screenshots/gallery/grid/1440-light.png"])
        self.assertEqual(result.returncode, 1)
        self.assertIn("No capture screenshots", result.stdout)


if __name__ == "__main__":
    unittest.main()
