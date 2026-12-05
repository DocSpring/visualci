"""Tests for migration_safety.py: python3 -m unittest scripts/ci/test_migration_safety.py"""

import os
import sys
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
        source = 'pub async fn migrate() {\n    tx.query("ALTER TABLE diffs \\\n        DROP COLUMN old_images").unprepared().await?;\n}\n'
        self.assertEqual(names(sql_of(source)), [("column", "old_images")])

    def test_the_whole_file_unextracted_finds_nothing(self):
        source = 'pub async fn migrate() { tx.query("ALTER TABLE t DROP COLUMN c").unprepared().await?; }'
        self.assertEqual(names(source), [])

