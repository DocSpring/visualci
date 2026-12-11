"""scripts/ci/check_npm_publish.py: a bare relative tarball path fails; ./, absolute and variable paths pass."""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(__file__))
import check_npm_publish  # noqa: E402


class BareTarballs(unittest.TestCase):
    def found(self, text):
        return [arg for _, arg in check_npm_publish.bare_tarballs(text)]

    def test_a_bare_relative_path_fails(self):
        self.assertEqual(self.found("npm publish packs/visualci-core-0.1.0.tgz --access public"),
                         ["packs/visualci-core-0.1.0.tgz"])
        self.assertEqual(self.found('  npm publish "packs/visualci-$p-$version.tgz" --provenance'),
                         ["packs/visualci-$p-$version.tgz"])

    def test_explicit_paths_pass(self):
        for line in ['npm publish ./packs/x.tgz', 'npm publish "$RUNNER_TEMP"/packs/"$p"/*.tgz',
                     'npm publish /tmp/x.tgz', 'npm publish ../x.tgz', 'npm publish --access public']:
            self.assertEqual(self.found(line), [], line)

    def test_prose_without_a_tarball_passes(self):
        self.assertEqual(self.found("Never `npm publish` a package folder"), [])


if __name__ == "__main__":
    unittest.main()
