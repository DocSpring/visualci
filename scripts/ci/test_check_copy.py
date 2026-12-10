"""Tests for scripts/ci/check_copy.py: what counts as copy, and what the rules catch and let through."""

import importlib.util
import os
import subprocess
import tempfile
import unittest

_spec = importlib.util.spec_from_file_location("check_copy", os.path.join(os.path.dirname(__file__), "check_copy.py"))
check_copy = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(check_copy)


def banned(text):
    return [pattern for rx, pattern, _ in check_copy.BANNED_RE if rx.search(text)]


class Extraction(unittest.TestCase):
    def write(self, suffix, text):
        f = tempfile.NamedTemporaryFile("w", suffix=suffix, delete=False, encoding="utf-8")
        f.write(text)
        f.close()
        self.addCleanup(os.unlink, f.name)
        return f.name

    def test_app_reads_jsx_text_and_prose_strings(self):
        path = self.write(".tsx", """
// A comment that says the hard part is never copy
/* nor this: carried forward */
export function Card({ n }: { n: number }) {
  return (
    <div className="card card-wide" title="Approve every change in this build">
      <p>Approved snapshots become the baseline for {n} later builds.</p>
      <svg><path d="M512 438.857H365.714C347.94 438.858 332.142 447.317 322.109 460.422" /></svg>
    </div>
  )
}
""")
        texts = [t for _, t in check_copy.app_copy(path)]
        self.assertIn("Approve every change in this build", texts)
        self.assertIn("Approved snapshots become the baseline for X later builds.", texts)
        joined = " ".join(texts)
        self.assertNotIn("hard part", joined)
        self.assertNotIn("carried forward", joined)
        self.assertNotIn("card card-wide", joined)
        self.assertNotIn("M512", joined)

    def test_a_double_slash_inside_a_string_is_not_a_comment(self):
        path = self.write(".ts", "const help = 'Open https://visualci.com/docs to read the quick start first.'\n")
        self.assertEqual([t for _, t in check_copy.app_copy(path)], ["Open https://visualci.com/docs to read the quick start first."])

    def test_markdown_reads_prose_and_front_matter_but_not_code_or_tables(self):
        path = self.write(".md", """---
title: Quick start
description: Send your first build in five minutes.
skill: visualci
---

# Quick start

The first paragraph
wraps over two lines.

- A list item is one passage.

```yaml
note: the hard part
```

| Setting | Means |
| --- | --- |
| a | carried forward |
""")
        texts = [t for _, t in check_copy.content_copy(path)]
        self.assertEqual(texts, [
            "Quick start",
            "Send your first build in five minutes.",
            "Quick start",
            "The first paragraph wraps over two lines.",
            "A list item is one passage.",
        ])

    def test_server_reads_rust_strings_and_schema_docs(self):
        path = self.write(".rs", r"""
// The hard part is never copy, nor /* carried forward */
#[derive(Deserialize, JsonSchema)]
pub struct Args {
    /// The build's number, from list_builds or the
    /// pull request's comment.
    pub build: i64,
}

/// A function's own docs are for the code's readers.
pub fn describe(n: i64) -> String {
    let sql = "SELECT id FROM builds WHERE project_id = $1 AND state = 'waiting'";
    tracing::warn!("the review page failed to load for this build");
    let help = r#"Approve a change only when the person you work for asked for it."#;
    format!("Build {n} has changes waiting \
             for review.")
}

#[cfg(test)]
mod tests {
    const OLD: &str = "A string the tests use, which is never shown to anyone at all.";
}
""")
        texts = [t for _, t in check_copy.server_copy(path)]
        self.assertIn("The build's number, from list_builds or the pull request's comment.", texts)
        self.assertIn("Approve a change only when the person you work for asked for it.", texts)
        self.assertIn("Build X has changes waiting for review.", texts)
        joined = " ".join(texts)
        absent = ("hard part", "carried forward", "function's own docs", "SELECT", "review page failed", "tests use")
        for phrase in absent:
            self.assertNotIn(phrase, joined)

    def test_server_files_are_the_ones_people_and_agents_read(self):
        for path in ("app/src/mcp/tools_builds.rs", "app/src/notify/render.rs", "app/src/forge/pr_comment.rs",
                     "app/src/forge/checks.rs", "crates/visualci-report/src/comment.rs"):
            self.assertTrue(check_copy.SERVER.match(path), path)
        for path in ("app/src/forge/github.rs", "app/src/domain/groups.rs", "app/src/http/ui/build_page.rs"):
            self.assertFalse(check_copy.SERVER.match(path), path)

    def test_markdown_drops_link_targets_and_inline_code(self):
        path = self.write(".md", "See [the CLI](/docs/reference/cli/) and `visualci upload --subset` for details.\n")
        self.assertEqual([t for _, t in check_copy.content_copy(path)], ["See the CLI and X for details."])


class Rules(unittest.TestCase):
    def test_phrases_nathan_struck_out(self):
        self.assertTrue(banned("This post is about the hard part."))
        self.assertTrue(banned("The rest are carried forward on the server."))
        self.assertTrue(banned("The note is kept with the review."))
        self.assertTrue(banned("A run of 500 or more is checked by group."))

    def test_contrast_and_stock_phrases(self):
        self.assertTrue(banned("It's not a tool, it's a mirror."))
        self.assertTrue(banned("VisualCI isn't just a diff viewer."))
        self.assertTrue(banned("This is not just a check."))
        self.assertTrue(banned("Let's dive into the setup."))
        self.assertTrue(banned("A seamless review for your agent."))

    def test_dashes_between_words(self):
        self.assertTrue(banned("The build — announced today — passed."))
        self.assertTrue(banned("The build -- announced today -- passed."))
        self.assertFalse(banned("—"))

    def test_ordinary_sentences_pass(self):
        for text in [
            "Backups are kept for 30 days.",
            "Keys are lower case letters and digits, not only digits.",
            "You see the lines that were added and removed, not only the pixels.",
            "Snapshots that weren't sent keep their last result instead of counting as removed.",
            "Run `visualci upload --subset` when some jobs may not run.",
        ]:
            self.assertEqual(banned(text), [], text)

    def test_word_count(self):
        self.assertEqual(check_copy.words("Approve it, or fix the code and push again."), 9)
        self.assertEqual(check_copy.words("VISUALCI_TOKEN isn't set: create one."), 5)


if __name__ == "__main__":
    unittest.main()


class Listing(unittest.TestCase):
    def test_an_uncommitted_file_is_checked_and_an_ignored_one_isnt(self):
        repo = tempfile.mkdtemp()
        run = lambda *a: subprocess.run(["git", *a], cwd=repo, check=True, capture_output=True)
        run("init", "-q")
        for name, text in [("committed.md", "a"), (".gitignore", "ignored.md\n"), ("new.md", "b"), ("ignored.md", "c")]:
            with open(os.path.join(repo, name), "w") as f:
                f.write(text)
        run("add", "committed.md", ".gitignore")
        here = os.getcwd()
        os.chdir(repo)
        self.addCleanup(os.chdir, here)
        self.assertEqual(sorted(check_copy.listed()), [".gitignore", "committed.md", "new.md"])
