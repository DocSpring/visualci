"""scripts/ci/links_live.sh: the links that failed or timed out in lychee's first pass are checked once more, alone,
and only that second answer counts; lychee failing for another reason ends it at once. The fake lychee on PATH gives
one answer a call."""

import json
import os
import pathlib
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "links_live.sh"
SHOT = "https://app.visualci.com/gallery/app/project/settings/member/1440-light.png"
REPORT = {
    "error_map": {"https://visualci.com/gallery/": [{"url": SHOT, "status": {"text": "Connection failed"}}]},
    "timeout_map": {"https://visualci.com/": [{"url": "https://example.com/slow", "status": {"text": "Timeout"}}]},
}


class LinksLive(unittest.TestCase):
    def run_links(self, *answers):
        """The script's exit status, its output, and each lychee call's arguments, with the file it checked again."""
        with tempfile.TemporaryDirectory() as temp:
            folder = pathlib.Path(temp)
            for n, (status, report) in enumerate(answers, 1):
                (folder / f"{n}.json").write_text(json.dumps(report))
                (folder / f"{n}.status").write_text(f"{status}\n")
            lychee = folder / "lychee"
            lychee.write_text(
                "#!/usr/bin/env bash\n"
                'here="$(dirname "$0")"\n'
                'echo "$*" >>"$here/calls"\n'
                'n=$(wc -l <"$here/calls")\n'
                'out=""; prev=""\n'
                'for a in "$@"; do [ "$prev" = --output ] && out=$a; prev=$a; done\n'
                '[ -n "$out" ] && cp "$here/$n.json" "$out"\n'
                '[ -z "$out" ] && cp "${@: -1}" "$here/rechecked"\n'
                'exit "$(cat "$here/$n.status")"\n'
            )
            lychee.chmod(0o755)
            pages = folder / "pages.txt"
            pages.write_text("https://visualci.com/\n")
            env = dict(os.environ, PATH=f"{folder}{os.pathsep}{os.environ['PATH']}", LINKS_RETRY_WAIT="0")
            result = subprocess.run([str(SCRIPT), str(pages)], env=env, capture_output=True, text=True)
            calls = (folder / "calls").read_text().splitlines()
            rechecked = (folder / "rechecked").read_text().split() if (folder / "rechecked").exists() else []
        return result.returncode, result.stdout + result.stderr, calls, rechecked

    def test_every_link_answering_needs_one_pass(self):
        status, out, calls, _ = self.run_links((0, {}))
        self.assertEqual((status, len(calls)), (0, 1), out)

    def test_failed_links_alone_are_checked_again_and_pass(self):
        status, out, calls, rechecked = self.run_links((2, REPORT), (0, {}))
        self.assertEqual((status, len(calls)), (0, 2), out)
        self.assertEqual(rechecked, [SHOT, "https://example.com/slow"])
        self.assertIn("2 link(s) failed; checking them again", out)
        self.assertIn(f"{SHOT} (on https://visualci.com/gallery/)", out)

    def test_a_link_failing_twice_fails_the_job(self):
        status, out, calls, _ = self.run_links((2, REPORT), (2, {}))
        self.assertEqual((status, len(calls)), (2, 2), out)

    def test_lychee_itself_failing_ends_it_at_once(self):
        status, out, calls, _ = self.run_links((1, {}))
        self.assertEqual((status, len(calls)), (1, 1), out)


if __name__ == "__main__":
    unittest.main()
