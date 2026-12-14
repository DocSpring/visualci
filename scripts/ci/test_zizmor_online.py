"""scripts/ci/zizmor_online.sh: zizmor's online audits tried again when it couldn't reach GitHub's API, and never
when it found something. A fake zizmor on PATH answers each try from a list."""

import os
import pathlib
import stat
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "zizmor_online.sh"
# What zizmor printed when a request to api.github.com failed (CI / security on #850, 13 Dec 2026)
NETWORK = """fatal: no audit was performed
'known-vulnerable-actions' audit failed on file://./.github/workflows/release-gallery-crate.yml

Caused by:
    0: error in 'known-vulnerable-actions' audit
    1: request error while accessing GitHub API
    2: Cache error: Cache error: error sending request for url (https://api.github.com/advisories)"""
FINDING = "error[unpinned-uses]: unpinned action reference\n1 finding: 0 informational, 0 low, 0 medium, 1 high"


def run(*answers):
    """Run the script with a zizmor that gives these (exit status, output) answers, one per try: its exit status,
    what it printed, and how many times zizmor ran."""
    with tempfile.TemporaryDirectory() as temp:
        bin_dir = pathlib.Path(temp)
        for i, (status, text) in enumerate(answers, 1):
            (bin_dir / f"answer{i}").write_text(text)
            (bin_dir / f"status{i}").write_text(str(status))
        fake = bin_dir / "zizmor"
        fake.write_text(
            '#!/usr/bin/env bash\nd=$(dirname "$0")\nn=$(( $(cat "$d/count" 2>/dev/null || echo 0) + 1 ))\n'
            'echo "$n" >"$d/count"\ncat "$d/answer$n"\nexit "$(cat "$d/status$n")"\n'
        )
        fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
        env = {**os.environ, "PATH": f"{bin_dir}:{os.environ['PATH']}", "ZIZMOR_RETRY_WAIT": "0"}
        done = subprocess.run([str(SCRIPT), "--no-progress", "."], env=env, capture_output=True, text=True)
        count = int((bin_dir / "count").read_text())
    return done.returncode, done.stdout, count


class ZizmorOnline(unittest.TestCase):
    def test_a_network_error_is_tried_again(self):
        status, out, count = run((1, NETWORK), (0, "No findings to report."))
        self.assertEqual((status, count), (0, 2), out)
        self.assertIn("couldn't reach GitHub's API (try 1 of 3)", out)

    def test_it_gives_up_after_three_network_errors(self):
        status, out, count = run((1, NETWORK), (1, NETWORK), (1, NETWORK))
        self.assertEqual((status, count), (1, 3), out)
        self.assertIn("couldn't reach GitHub's API in 3 tries", out)

    def test_a_finding_fails_at_once(self):
        status, out, count = run((14, FINDING))
        self.assertEqual((status, count), (14, 1), out)
        self.assertIn("unpinned-uses", out)

    def test_a_finding_after_a_network_error_fails(self):
        status, out, count = run((1, NETWORK), (14, FINDING))
        self.assertEqual((status, count), (14, 2), out)


if __name__ == "__main__":
    unittest.main()
