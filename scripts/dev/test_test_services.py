"""Tests of scripts/dev/test-services.sh's name filters. `ours` decides which databases on docspring-dev's shared test
Postgres may be dropped after 6 hours, so it must pass VisualCI's leftovers only, never another project's, a live
preview's or a base test database. `idle` decides which may be dropped after 3 days idle: every test database, bases
included, never a development one. `base` decides which base test databases it makes, so it must never pass one the
6-hour cleanup would drop."""

import os
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "test-services.sh")


def ours(name, live=""):
    return call("ours", name, live)


def base(name):
    return call("base", name, "")


def idle(name):
    return call("idle", name, "")


def call(function, name, live):
    with tempfile.TemporaryDirectory() as state:
        env = {**os.environ, "TEST_SERVICES_FUNCTIONS_ONLY": "1", "VISUALCI_TEST_SERVICES_STATE": state}
        run = subprocess.run(
            ["bash", "-c", f'source "$0"; {function} "$1" "$2"', SCRIPT, name, live], env=env, capture_output=True, text=True
        )
    return run.returncode == 0


class Ours(unittest.TestCase):
    def test_visualcis_test_copies_may_go(self):
        for name in ["visualci_app_test_1", "visualci_app_test_sc10700_4", "visualci_app_cutover_12", "visualci_app_x_123"]:
            self.assertTrue(ours(name), name)

    def test_other_projects_and_visualcis_other_databases_never_do(self):
        for name in [
            "fleetlayer_cloud_test_9503_4",
            "laravel_test_1",
            "x_4",
            "postgres",
            "visualci",
            "visualci_server_3",
            "visualci_screenshots_1",
            "visualci_app",
            "visualci_app_",
            "visualci_app_x",
            "visualci_app_development",
            "visualci_app_test",
            "visualci_app_test_sc10700",
            "visualci_app_1",
            "visualci_app_x_1a",
            "visualci_apps_1",
            "my_visualci_app_test_1",
        ]:
            self.assertFalse(ours(name), name)

    def test_a_name_that_could_break_out_of_its_drop_never_does(self):
        for name in ['visualci_app_x"; DROP DATABASE postgres; --', "visualci_app_X", "visualci_app_a b", "visualci_app_é"]:
            self.assertFalse(ours(name), name)

    def test_a_previews_database_goes_only_once_its_containers_are_gone(self):
        self.assertTrue(ours("visualci_preview_old_one", "max_changed boxes"))
        self.assertFalse(ours("visualci_preview_max_changed", "max_changed boxes"))
        self.assertFalse(ours("visualci_preview_", ""))


class Idle(unittest.TestCase):
    def test_every_test_database_may_go_after_3_days(self):
        for name in [
            "visualci_app_test",
            "visualci_app_test_sc10697",
            "visualci_app_test_sc10697_3",
            "visualci_app_test_sc10697_contention",
            "visualci_app_test_contention",
        ]:
            self.assertTrue(idle(name), name)

    def test_a_development_or_other_database_never_does(self):
        for name in [
            "visualci_app_development",
            "visualci_app_tests",
            "visualci_app_test_",
            "visualci_app_x_1",
            "visualci_preview_x",
            "visualci",
            "postgres",
            "my_visualci_app_test",
            'visualci_app_test_x"; DROP DATABASE postgres; --',
            "visualci_app_test_X",
            "visualci_app_test_é",
        ]:
            self.assertFalse(idle(name), name)


class Base(unittest.TestCase):
    def test_visualci_app_test_and_a_story_base_are_made_and_never_dropped(self):
        for name in ["visualci_app_test", "visualci_app_test_sc10697", "visualci_app_test_unstable_snapshots", "visualci_app_test_" + "a" * 45]:
            self.assertTrue(base(name), name)
            self.assertFalse(ours(name), name)

    def test_a_copy_or_any_other_database_is_never_made(self):
        for name in [
            "visualci_app_test_1",
            "visualci_app_test_10697",
            "visualci_app_test_sc10697_3",
            "visualci_app_test_",
            "visualci_app_tests",
            "visualci_app_development",
            "visualci_preview_x",
            "postgres",
            'visualci_app_test_x"; DROP DATABASE postgres; --',
            "visualci_app_test_X",
            "visualci_app_test_" + "a" * 39 + "_123456",
        ]:
            self.assertFalse(base(name), name)


if __name__ == "__main__":
    unittest.main()
