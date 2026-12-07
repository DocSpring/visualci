"""Tests of scripts/dev/test-services.sh's name filter (`ours`): it decides which databases on docspring-dev's shared
test Postgres may be dropped, so it must pass VisualCI's leftovers only, never another project's or a live preview's."""

import os
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "test-services.sh")


def ours(name, live=""):
    with tempfile.TemporaryDirectory() as state:
        env = {**os.environ, "TEST_SERVICES_FUNCTIONS_ONLY": "1", "VISUALCI_TEST_SERVICES_STATE": state}
        run = subprocess.run(
            ["bash", "-c", 'source "$0"; ours "$1" "$2"', SCRIPT, name, live], env=env, capture_output=True, text=True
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


if __name__ == "__main__":
    unittest.main()
