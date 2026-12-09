"""Tests of where scripts/on-dev builds: never on a shared machine without a build slot. A checkout with no .dev-host
once built on docspring-dev with none, and a whole app-suite link there took its host's memory (9 Dec 2026)."""

import os
import shutil
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "on-dev")

# A stand-in fleetlayer that prints the lease it was asked for and stops there.
FAKE_FLEETLAYER = '#!/bin/sh\necho "fleetlayer $1 $2 $3"\n'


def on_dev(*args, dev_host=None, lease=None, on_dev_host=None, fleetlayer=True):
    with tempfile.TemporaryDirectory() as root:
        checkout, bin_dir = os.path.join(root, "checkout"), os.path.join(root, "bin")
        os.makedirs(os.path.join(checkout, "scripts"))
        os.makedirs(bin_dir)
        shutil.copy(SCRIPT, os.path.join(checkout, "scripts", "on-dev"))
        subprocess.run(["git", "init", "-q", checkout], check=True)
        if dev_host is not None:
            with open(os.path.join(checkout, ".dev-host"), "w") as f:
                f.write(dev_host)
        if fleetlayer:
            path = os.path.join(bin_dir, "fleetlayer")
            with open(path, "w") as f:
                f.write(FAKE_FLEETLAYER)
            os.chmod(path, 0o755)
        # git, awk and the shell, but no fleetlayer of the machine's own.
        tools = os.path.join(root, "tools")
        os.makedirs(tools)
        for tool in ("git", "awk", "grep", "basename", "head", "sed", "env", "bash", "sh"):
            found = shutil.which(tool)
            if found:
                os.symlink(found, os.path.join(tools, tool))
        env = {"PATH": f"{bin_dir}:{tools}", "HOME": root}
        if lease:
            env["FLEETLAYER_LEASE_KIND"] = lease
        if on_dev_host:
            env["ON_DEV_HOST"] = on_dev_host
        run = subprocess.run(
            ["bash", os.path.join(checkout, "scripts", "on-dev"), *args],
            cwd=checkout,
            env=env,
            capture_output=True,
            text=True,
        )
    return run.returncode, run.stdout.strip(), run.stderr.strip()


class NoDevHost(unittest.TestCase):
    def test_a_build_takes_a_slot_from_the_build_pool(self):
        self.assertEqual(on_dev("test")[1], "fleetlayer lease run build")

    def test_a_lint_takes_a_light_slot(self):
        self.assertEqual(on_dev("clippy")[1], "fleetlayer lease run build-light")

    def test_inside_the_pools_lease_it_builds_on_the_box_it_was_lent(self):
        self.assertEqual(on_dev("host", lease="agents-build-3")[1], "agents-build-3")
        self.assertEqual(on_dev("host", lease="agents-build-3-light")[1], "agents-build-3")
        self.assertEqual(on_dev("host", lease="docspring-dev")[1], "docspring-dev.hs")

    def test_without_fleetlayer_it_stops(self):
        status, _, error = on_dev("test", fleetlayer=False)
        self.assertEqual(status, 1)
        self.assertIn("ON_DEV_HOST", error)

    def test_on_dev_host_builds_there_with_no_lease(self):
        self.assertEqual(on_dev("host", on_dev_host="my-box")[1], "my-box")


class DevHostWithoutPool(unittest.TestCase):
    HOSTS = "docspring-dev.hs docspring-dev 12G 6G\nagents-build-1 agents-build-1 12G 6G\n"

    def test_a_build_takes_the_first_lines_slot(self):
        self.assertEqual(on_dev("test", dev_host=self.HOSTS)[1], "fleetlayer lease run docspring-dev")
        self.assertEqual(on_dev("fmt", dev_host=self.HOSTS)[1], "fleetlayer lease run docspring-dev-light")

    def test_inside_a_lease_it_builds_on_that_leases_line(self):
        self.assertEqual(on_dev("host", dev_host=self.HOSTS, lease="agents-build-1")[1], "agents-build-1")


class PoolLine(unittest.TestCase):
    def test_a_pool_line_alone_builds_on_the_box_it_was_lent(self):
        self.assertEqual(on_dev("test", dev_host="pool build\n")[1], "fleetlayer lease run build")
        self.assertEqual(on_dev("host", dev_host="pool build\n", lease="agents-build-5")[1], "agents-build-5")


if __name__ == "__main__":
    unittest.main()
