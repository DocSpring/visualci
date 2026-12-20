"""scripts/ci/wrangler_deploy.sh: visualci.com's deploy tried again when Cloudflare's API had a server error or the
network failed, and never on any other failure. The fake npx on PATH gives one answer a try."""

import os
import pathlib
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "wrangler_deploy.sh"
# What wrangler printed when /zones failed after the upload (CI / site-gallery on main, 14 Dec 2026)
SERVER_ERROR = """Uploaded visualci-site (2.37 sec)
X [ERROR] A request to the Cloudflare API (/zones) failed.
  unhandled server error [code: 500]"""
BAD_TOKEN = "X [ERROR] A request to the Cloudflare API (/memberships) failed.\n  Authentication error [code: 10000]"
DEPLOYED = "Deployed visualci-site triggers"


class WranglerDeploy(unittest.TestCase):
    def deploy(self, *answers):
        """The script's exit status, its output, and the arguments of each npx it ran."""
        with tempfile.TemporaryDirectory() as temp:
            folder = pathlib.Path(temp)
            for n, (status, text) in enumerate(answers, 1):
                (folder / f"{n}.out").write_text(text + "\n")
                (folder / f"{n}.status").write_text(f"{status}\n")
            npx = folder / "npx"
            npx.write_text(
                "#!/usr/bin/env bash\n"
                'cd "$(dirname "$0")"\n'
                'echo "$*" >>calls\n'
                "n=$(wc -l <calls)\n"
                'cat "$n.out"\n'
                'exit "$(cat "$n.status")"\n'
            )
            npx.chmod(0o755)
            env = dict(os.environ, PATH=f"{folder}{os.pathsep}{os.environ['PATH']}", WRANGLER_RETRY_WAIT="0")
            result = subprocess.run([str(SCRIPT)], env=env, capture_output=True, text=True)
            calls = (folder / "calls").read_text().splitlines()
        return result.returncode, result.stdout, calls

    def test_a_server_error_is_deployed_again(self):
        status, out, calls = self.deploy((1, SERVER_ERROR), (0, DEPLOYED))
        self.assertEqual(status, 0, out)
        self.assertEqual(calls, ["--yes wrangler@4.168.0 deploy"] * 2)
        self.assertIn("Cloudflare's API failed (try 1 of 3)", out)

    def test_three_server_errors_fail(self):
        status, out, calls = self.deploy(*[(1, SERVER_ERROR)] * 3)
        self.assertEqual((status, len(calls)), (1, 3), out)
        self.assertIn("Cloudflare's API failed in 3 tries", out)

    def test_a_network_error_is_deployed_again(self):
        status, out, calls = self.deploy((1, "X [ERROR] fetch failed"), (0, DEPLOYED))
        self.assertEqual((status, len(calls)), (0, 2), out)

    def test_any_other_failure_ends_it_at_once(self):
        status, out, calls = self.deploy((7, BAD_TOKEN))
        self.assertEqual((status, len(calls)), (7, 1), out)
        self.assertIn("Authentication error", out)


if __name__ == "__main__":
    unittest.main()
