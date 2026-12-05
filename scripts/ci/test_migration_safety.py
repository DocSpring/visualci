"""Tests for migration_safety.py: python3 -m unittest scripts/ci/test_migration_safety.py"""

import os
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(__file__))
from migration_safety import allowed, removed_names, sql_of  # noqa: E402


def names(sql):
    return [(kind, name) for kind, name, _ in removed_names(sql)]


class RemovedNames(unittest.TestCase):
    def test_the_4_dec_migration_drops_the_column_the_old_release_read(self):
        sql = """
        ALTER TABLE organizations ADD COLUMN setup_shown BOOLEAN;
        UPDATE organizations SET setup_shown = false WHERE setup_dismissed_at IS NOT NULL;
        ALTER TABLE organizations DROP COLUMN setup_dismissed_at;
        """
        self.assertEqual(names(sql), [("column", "setup_dismissed_at")])

    def test_drops_renames_and_retypes(self):
        sql = """
        ALTER TABLE builds DROP COLUMN IF EXISTS a, DROP COLUMN "b";
        ALTER TABLE builds RENAME COLUMN c TO d;
        ALTER TABLE builds RENAME e TO f;
        ALTER TABLE builds ALTER COLUMN g TYPE BIGINT, ALTER h SET DATA TYPE TEXT;
        ALTER TABLE old_things RENAME TO new_things;
        DROP TABLE IF EXISTS t1, t2 CASCADE;
        """
        self.assertEqual(
            names(sql),
            [("column", "a"), ("column", "b"), ("column", "c"), ("column", "e"), ("column", "g"), ("column", "h"),
             ("table", "old_things"), ("table", "t1"), ("table", "t2")],
        )

    def test_additions_constraints_defaults_and_comments_are_safe(self):
        sql = """
        -- ALTER TABLE x DROP COLUMN y;
        /* DROP TABLE z; */
        ALTER TABLE builds ADD COLUMN base_branch TEXT;
        ALTER TABLE builds DROP CONSTRAINT builds_check, ALTER COLUMN x DROP DEFAULT, ALTER COLUMN y DROP NOT NULL;
        ALTER TABLE builds RENAME CONSTRAINT a TO b;
        CREATE INDEX i ON builds (x);
        DROP INDEX IF EXISTS i;
        """
        self.assertEqual(names(sql), [])

    def test_a_required_column_without_a_default_breaks_the_old_inserts(self):
        sql = """
        ALTER TABLE builds ADD COLUMN a TEXT NOT NULL, ADD COLUMN b INT NOT NULL DEFAULT 0, ADD COLUMN c TEXT;
        ALTER TABLE organizations ADD COLUMN t DOUBLE PRECISION NOT NULL DEFAULT 0 CHECK (t >= 0 AND t <= 1);
        """
        self.assertEqual(names(sql), [("table (a required column with no default added to it)", "builds")])

    def test_a_contract_line_lets_a_name_through(self):
        self.assertEqual(allowed("-- contract: state: the old code's `state` is builds.state, not this table's\n"), {"state"})


if __name__ == "__main__":
    unittest.main()


class SqlOf(unittest.TestCase):
    """Migrations are Rust files: the SQL has to come out of their string literals first."""

    def test_a_raw_string_constant(self):
        source = '''//! Drops a column; the comment's semicolon doesn't matter.
use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r#"
ALTER TABLE planes ADD COLUMN sent_at TIMESTAMPTZ, DROP COLUMN address;
"#;
'''
        self.assertEqual(names(sql_of(source)), [("column", "address")])

    def test_a_plain_string_in_the_call(self):
        source = '''use laravel::db::AnyTransaction;
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE diffs DROP COLUMN \\"comment_images\\"").unprepared().await?;
    Ok(())
}
'''
        self.assertEqual(names(sql_of(source)), [("column", "comment_images")])

    def test_a_plain_string_with_line_continuations(self):
        # The break between COLUMN and the name: unjoined, the parser would read the column as `COLUMN`.
        source = 'pub async fn migrate() {\n    tx.query("ALTER TABLE diffs DROP COLUMN \\\n        old_images").unprepared().await?;\n}\n'
        self.assertEqual(names(sql_of(source)), [("column", "old_images")])

    def test_the_whole_file_unextracted_finds_nothing(self):
        source = 'pub async fn migrate() { tx.query("ALTER TABLE t DROP COLUMN c").unprepared().await?; }'
        self.assertEqual(names(source), [])



# The 4 Dec migration's file as it merged (#172): its SQL is in a raw string constant, past the Rust code. (Its DROP is
# the literal's third statement, so even the old whole-file split found it; DROP_FIRST below is the shape it missed.)
MIGRATION_4_DEC = """//! The organization's settings page.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r#"
ALTER TABLE organizations ADD COLUMN setup_shown BOOLEAN;
UPDATE organizations SET setup_shown = false WHERE setup_dismissed_at IS NOT NULL;
ALTER TABLE organizations DROP COLUMN setup_dismissed_at;
%s
ALTER TABLE organizations
    ADD COLUMN project_threshold DOUBLE PRECISION NOT NULL DEFAULT 0
        CHECK (project_threshold >= 0 AND project_threshold <= 1),
    ADD COLUMN project_comment_when_unchanged BOOLEAN NOT NULL DEFAULT false;
"#;
"""

DROP_FIRST = """use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query("ALTER TABLE organizations DROP COLUMN setup_dismissed_at").unprepared().await?;
    Ok(())
}
"""


class TheScriptOnARepository(unittest.TestCase):
    """The whole script, run in a repository shaped like #172: the base's code reads the column, the change adds the
    migration that drops it."""

    SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "migration_safety.py")

    def check(self, migration):
        with tempfile.TemporaryDirectory() as repo:
            def git(*args):
                subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args], cwd=repo, check=True,
                               capture_output=True)

            git("init", "-q", "-b", "main")
            os.makedirs(os.path.join(repo, "app/src/models"))
            os.makedirs(os.path.join(repo, "app/database/migrations"))
            with open(os.path.join(repo, "app/src/models/organizations.rs"), "w") as f:
                f.write("pub struct Organization {\n    pub setup_dismissed_at: Option<Timestamp>,\n}\n")
            git("add", "-A")
            git("commit", "-q", "-m", "base")
            with open(os.path.join(repo, "app/database/migrations/2026_12_06_000000_organization_settings.rs"), "w") as f:
                f.write(migration)
            git("add", "-A")
            git("commit", "-q", "-m", "the migration")
            return subprocess.run([sys.executable, "-I", self.SCRIPT, "HEAD~1"], cwd=repo, capture_output=True, text=True)

    def test_the_4_dec_migration_fails(self):
        result = self.check(MIGRATION_4_DEC % "")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("`setup_dismissed_at`", result.stderr)

    def test_a_drop_first_in_its_string_fails(self):
        # Split on `;` without sql_of, this statement started with `use laravel…pub async fn…`, and nothing matched.
        result = self.check(DROP_FIRST)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("`setup_dismissed_at`", result.stderr)

    def test_a_contract_line_lets_it_through(self):
        result = self.check(MIGRATION_4_DEC % "-- contract: setup_dismissed_at: a test of the escape hatch")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
