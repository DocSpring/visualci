"""Tests of scripts/release/orb_bump.py: python3 -m unittest scripts/release/test_orb_bump.py"""

import os
import subprocess
import sys
import tempfile
import unittest

import yaml

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "orb_bump.py")
ORB = {
    "version": 2.1,
    "commands": {
        "install": {
            "parameters": {
                "version": {"type": "string", "default": "0.2.59"},
                "dir": {"type": "string", "default": "$HOME/.local/bin", "description": "Where it goes."},
            },
            "steps": [{"run": {"command": "curl -fsSL https://example.test | sh"}}],
        }
    },
    "executors": {"default": {"docker": [{"image": "cimg/base:current"}], "resource_class": "small"}},
    "jobs": {
        "finalize": {
            "executor": "default",
            "parameters": {"strict": {"type": "boolean", "default": False}},
            "steps": ["install"],
        }
    },
}


def run(old, new):
    """(exit status, stdout, stderr) of the script on these two orbs."""
    with tempfile.TemporaryDirectory() as d:
        paths = []
        for name, orb in (("published.yml", old), ("new.yml", new)):
            paths.append(os.path.join(d, name))
            with open(paths[-1], "w") as f:
                yaml.safe_dump(orb, f)
        r = subprocess.run([sys.executable, SCRIPT, *paths], capture_output=True, text=True)
        return r.returncode, r.stdout.strip(), r.stderr


def changed(edit):
    new = yaml.safe_load(yaml.safe_dump(ORB))
    edit(new)
    return new


class OrbBump(unittest.TestCase):
    def test_a_change_inside_steps_and_a_new_release_is_a_patch(self):
        def edit(o):
            o["commands"]["install"]["steps"][0]["run"]["command"] += " || retry"
            o["commands"]["install"]["parameters"]["version"]["default"] = "0.2.60"
            o["commands"]["install"]["parameters"]["dir"]["description"] = "Where the CLI goes."

        self.assertEqual(run(ORB, changed(edit))[:2], (0, "patch"))

    def test_an_interface_that_only_grew_is_a_minor(self):
        cases = {
            "a new command": lambda o: o["commands"].update({"check": {"steps": ["install"]}}),
            "a new parameter with a default": lambda o: o["jobs"]["finalize"]["parameters"].update(
                {"quiet": {"type": "boolean", "default": True}}
            ),
        }
        for what, edit in cases.items():
            with self.subTest(what):
                self.assertEqual(run(ORB, changed(edit))[:2], (0, "minor"))

    def test_a_breaking_change_is_left_to_a_person(self):
        cases = {
            "a removed command": lambda o: o["commands"].pop("install"),
            "a removed parameter": lambda o: o["commands"]["install"]["parameters"].pop("dir"),
            "a changed default": lambda o: o["jobs"]["finalize"]["parameters"]["strict"].update({"default": True}),
            "a changed type": lambda o: o["jobs"]["finalize"]["parameters"]["strict"].update({"type": "string"}),
            "a new required parameter": lambda o: o["jobs"]["finalize"]["parameters"].update(
                {"token": {"type": "string"}}
            ),
            "an executor on another machine": lambda o: o["executors"]["default"].update({"macos": {"xcode": "16.0"}}),
            "a job on another executor": lambda o: o["jobs"]["finalize"].update({"executor": "big"}),
        }
        for what, edit in cases.items():
            with self.subTest(what):
                status, out, err = run(ORB, changed(edit))
                self.assertEqual((status, out), (1, ""))
                self.assertIn("publish a major version by hand", err)


    def test_an_empty_published_orb_is_refused(self):
        status, out, err = run({}, ORB)
        self.assertEqual((status, out), (1, ""))
        self.assertIn("no commands, jobs or executors", err)


if __name__ == "__main__":
    unittest.main()
