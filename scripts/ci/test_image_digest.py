"""Tests of scripts/ci/image_digest.sh with a stub docker: python3 -m unittest scripts/ci/test_image_digest.py"""

import os
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "image_digest.sh")

# A stub `docker buildx imagetools inspect`: each call takes the next line of $STUB_PLAN (ok, missing or eof).
STUB = """#!/usr/bin/env bash
n=$(($(cat "$STUB_DIR/calls" 2>/dev/null || echo 0) + 1))
echo "$n" > "$STUB_DIR/calls"
case $(sed -n "${n}p" "$STUB_DIR/plan") in
  ok) echo '{"mediaType":"application/vnd.oci.image.index.v1+json","digest":"sha256:abc123"}' ;;
  missing) echo "ERROR: ghcr.io/docspring/visualci-renderer:inputs-x: not found" >&2; exit 1 ;;
  unknown) echo "ERROR: unexpected status: 404 Not Found: manifest unknown" >&2; exit 1 ;;
  warned) echo "WARNING: a config warning" >&2; echo '{"digest":"sha256:abc123"}' ;;
  page) echo 'ERROR: unexpected status: 503 <html><title>Page not found</title></html>' >&2; exit 1 ;;
  nodocker) echo "bash: docker: command not found" >&2; exit 127 ;;
  *) echo 'ERROR: failed to do request: Head "https://ghcr.io/v2/...": EOF' >&2; exit 1 ;;
esac
"""


class ImageDigest(unittest.TestCase):
    def run_with(self, *plan):
        with tempfile.TemporaryDirectory() as stub_dir:
            with open(os.path.join(stub_dir, "plan"), "w") as f:
                f.write("\n".join(plan) + "\n")
            docker = os.path.join(stub_dir, "docker")
            with open(docker, "w") as f:
                f.write(STUB)
            os.chmod(docker, 0o755)
            env = dict(os.environ, PATH=f"{stub_dir}:{os.environ['PATH']}", STUB_DIR=stub_dir, IMAGE_DIGEST_RETRY_DELAY="0")
            result = subprocess.run([SCRIPT, "ghcr.io/docspring/visualci-renderer:inputs-x"], env=env, capture_output=True, text=True)
            with open(os.path.join(stub_dir, "calls")) as f:
                calls = int(f.read())
            return result, calls

    def test_an_image_that_exists_prints_its_digest(self):
        result, calls = self.run_with("ok")
        self.assertEqual((result.returncode, result.stdout, calls), (0, "sha256:abc123\n", 1))

    def test_an_image_the_registry_doesnt_have_prints_nothing_at_once(self):
        result, calls = self.run_with("missing")
        self.assertEqual((result.returncode, result.stdout, calls), (0, "", 1))

    def test_manifest_unknown_is_missing_too(self):
        result, calls = self.run_with("unknown")
        self.assertEqual((result.returncode, result.stdout, calls), (0, "", 1))

    def test_a_warning_on_stderr_doesnt_spoil_a_lookup_that_worked(self):
        result, calls = self.run_with("warned")
        self.assertEqual((result.returncode, result.stdout, calls), (0, "sha256:abc123\n", 1))

    def test_other_text_that_says_not_found_is_an_error(self):
        # An error page, or no docker at all: never "not built"
        for plan in ("page", "nodocker"):
            result, calls = self.run_with(plan, plan, plan, plan)
            self.assertEqual((result.returncode, result.stdout, calls), (1, "", 4), plan)

    def test_a_registry_hiccup_is_retried(self):
        result, calls = self.run_with("eof", "eof", "ok")
        self.assertEqual((result.returncode, result.stdout, calls), (0, "sha256:abc123\n", 3))

    def test_an_error_that_persists_fails_and_never_reads_as_missing(self):
        result, calls = self.run_with("eof", "eof", "eof", "eof")
        self.assertEqual((result.returncode, result.stdout, calls), (1, "", 4))
        self.assertIn("::error::couldn't look up", result.stderr)


if __name__ == "__main__":
    unittest.main()
