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
# A stand-in ssh: `ssh -G <host>` answers an alias's address (or, without one, the name itself); anything else is a
# build reaching a machine, which no test may do.
FAKE_SSH = '#!/bin/sh\n[ "$1" = -G ] && { echo "hostname 192.0.2.1"; exit 0; }\necho "ssh $1"; exit 3\n'
FAKE_SSH_NO_ALIAS = '#!/bin/sh\n[ "$1" = -G ] && { echo "hostname $2"; exit 0; }\necho "ssh $1"; exit 3\n'


def on_dev(*args, dev_host=None, lease=None, pool=None, on_dev_host=None, fleetlayer=True, ssh_alias=True):
    with tempfile.TemporaryDirectory() as root:
        checkout, bin_dir = os.path.join(root, "checkout"), os.path.join(root, "bin")
        os.makedirs(os.path.join(checkout, "scripts"))
        os.makedirs(bin_dir)
        shutil.copy(SCRIPT, os.path.join(checkout, "scripts", "on-dev"))
        subprocess.run(["git", "init", "-q", checkout], check=True)
        if dev_host is not None:
            with open(os.path.join(checkout, ".dev-host"), "w") as f:
                f.write(dev_host)
        fakes = {"ssh": FAKE_SSH if ssh_alias else FAKE_SSH_NO_ALIAS}
        if fleetlayer:
            fakes["fleetlayer"] = FAKE_FLEETLAYER
        for tool, script in fakes.items():
            path = os.path.join(bin_dir, tool)
            with open(path, "w") as f:
                f.write(script)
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
        if pool:
            env["FLEETLAYER_LEASE_POOL"] = pool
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
        self.assertEqual(on_dev("host", lease="agents-build-3", pool="build")[1], "agents-build-3")
        self.assertEqual(on_dev("host", lease="agents-build-3-light", pool="build-light")[1], "agents-build-3")
        self.assertEqual(on_dev("host", lease="docspring-dev", pool="build")[1], "docspring-dev.hs")

    def test_outside_a_lease_host_says_the_pool_decides(self):
        self.assertEqual(on_dev("host")[1], "a member of the build pool")

    def test_a_lent_box_with_no_ssh_host_stops(self):
        status, _, error = on_dev("host", lease="laptop-build", pool="build", ssh_alias=False)
        self.assertEqual(status, 1)
        self.assertIn("laptop-build", error)

    def test_another_leases_kind_isnt_taken_for_a_host(self):
        self.assertEqual(on_dev("host", lease="cigen-agents", pool="cigen")[1], "docspring-dev.hs")

    def test_a_test_database_run_takes_its_hosts_slot(self):
        self.assertEqual(on_dev("run", "env", "DATABASE_URL=x")[1], "fleetlayer lease run docspring-dev")

    def test_without_fleetlayer_it_stops(self):
        status, _, error = on_dev("test", fleetlayer=False)
        self.assertEqual(status, 1)
        self.assertIn("ON_DEV_HOST", error)

    def test_on_dev_host_builds_there_with_no_lease(self):
        self.assertEqual(on_dev("host", on_dev_host="my-box")[1], "my-box")

    def test_a_build_names_its_machine_and_slot_first(self):
        _, out, error = on_dev("fmt", lease="agents-build-3-light", pool="build-light")
        self.assertEqual(error.splitlines()[0], "scripts/on-dev: fmt on agents-build-3 (slot: agents-build-3-light)")
        self.assertEqual(out, "ssh agents-build-3", "then it reaches that machine (the stand-in ssh stops it)")


class DevHostWithoutPool(unittest.TestCase):
    HOSTS = "docspring-dev.hs docspring-dev 12G 6G\nagents-build-1 agents-build-1 12G 6G\n"

    def test_a_build_takes_the_first_lines_slot(self):
        self.assertEqual(on_dev("test", dev_host=self.HOSTS)[1], "fleetlayer lease run docspring-dev")
        self.assertEqual(on_dev("fmt", dev_host=self.HOSTS)[1], "fleetlayer lease run docspring-dev-light")

    def test_inside_a_lease_it_builds_on_that_leases_line(self):
        self.assertEqual(on_dev("host", dev_host=self.HOSTS, lease="agents-build-1")[1], "agents-build-1")

    def test_without_fleetlayer_it_stops(self):
        status, _, error = on_dev("test", dev_host=self.HOSTS, fleetlayer=False)
        self.assertEqual(status, 1)
        self.assertIn("ON_DEV_HOST", error)

    def test_a_line_with_no_slot_stops(self):
        status, out, error = on_dev("test", dev_host="docspring-dev.hs\n")
        self.assertEqual((status, out), (1, ""))
        self.assertIn("no build slot", error)


class PoolLine(unittest.TestCase):
    def test_a_pool_line_alone_builds_on_the_box_it_was_lent(self):
        self.assertEqual(on_dev("test", dev_host="pool build\n")[1], "fleetlayer lease run build")
        self.assertEqual(on_dev("host", dev_host="pool build\n", lease="agents-build-5", pool="build")[1], "agents-build-5")


if __name__ == "__main__":
    unittest.main()
