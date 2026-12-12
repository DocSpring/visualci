"""Tests of scripts/ci/unpack_visual.sh: python3 -m unittest scripts/ci/test_unpack_visual.py"""

import os
import subprocess
import tarfile
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "unpack_visual.sh")


class UnpackVisual(unittest.TestCase):
    def run_with(self, *parts):
        """Each part a list of paths, as capture.tgz, capture-2x.tgz... in order; returns the result and the files
        unpacked."""
        names = ["capture", "gallery"] if len(parts) == 2 else [f"part{i}" for i in range(len(parts))]
        with tempfile.TemporaryDirectory() as work:
            for name, paths in zip(names, parts):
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
            args = [f"../{name}.tgz" for name in names]
            result = subprocess.run([SCRIPT, *args], cwd=out, capture_output=True, text=True)
            unpacked = sorted(os.path.relpath(os.path.join(d, f), out) for d, _, fs in os.walk(out) for f in fs)
            return result, unpacked

    def test_two_halves_unpack_into_one_tree(self):
        result, unpacked = self.run_with(
            ["tmp/visual/screenshots/home/1440-light.png", "tmp/visualci"],
            ["tmp/visual/screenshots/gallery/grid/1440-light.png", "tmp/visual/x/__snapshots__/a.snap"],
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(len(unpacked), 4)

    def test_three_parts_unpack_into_one_tree(self):
        # The two capture jobs' (1x, 2x) and the gallery's
        result, unpacked = self.run_with(
            ["tmp/visual/screenshots/app/org/1440-light.png", "tmp/visualci"],
            ["tmp/visual/screenshots/app/org/1440-light-2x.png"],
            ["tmp/visual/screenshots/gallery/grid/1440-light.png"],
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(len(unpacked), 4)

    def test_a_file_in_two_of_three_parts_fails_and_unpacks_nothing(self):
        same = "tmp/visual/screenshots/app/org/1440-light.png"
        result, unpacked = self.run_with([same], ["tmp/visual/screenshots/app/org/1440-light-2x.png"], [same])
        self.assertEqual(result.returncode, 1)
        self.assertIn(same, result.stdout)
        self.assertEqual(unpacked, [])

    def test_a_file_in_both_halves_fails_and_unpacks_nothing(self):
        same = "tmp/visual/screenshots/gallery/grid/1440-light.png"
        result, unpacked = self.run_with(["tmp/visual/screenshots/home/1440-light.png", same], [same])
        self.assertEqual(result.returncode, 1)
        self.assertIn(same, result.stdout)
        self.assertEqual(unpacked, [])

    def test_a_half_without_screenshots_fails(self):
        result, unpacked = self.run_with(["tmp/visual/screenshots/home/1440-light.png"], ["tmp/visual/other.txt"])
        self.assertEqual(result.returncode, 1)
        self.assertIn("gallery.tgz has no screenshots", result.stdout)
        self.assertEqual(unpacked, [])

    def test_an_empty_half_fails(self):
        result, _ = self.run_with([], ["tmp/visual/screenshots/gallery/grid/1440-light.png"])
        self.assertEqual(result.returncode, 1)
        self.assertIn("capture.tgz has no screenshots", result.stdout)


if __name__ == "__main__":
    unittest.main()
