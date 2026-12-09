#!/usr/bin/env python3
"""Every lint suppression in the repository is one somebody agreed to (sc-9611).

A suppression (Rust's #[allow(...)], `@ts-expect-error`, `# noqa`, `rubocop:disable`, `shellcheck disable=`, a zizmor
or hadolint ignore, and the like) silences a check for good, so each one is listed in scripts/ci/suppressions.txt with
the reason for it. A new one fails until it's added there (and the reason is in the diff a reviewer reads). One that's
gone must be deleted from the list, so it never quietly allows a later one.

  scripts/ci/check_suppressions.py
"""

import collections
import os
import re
import subprocess
import sys

LIST = "scripts/ci/suppressions.txt"
SKIP = re.compile(r"\.(md|txt|png|jpe?g|gif|webp|ico|pdf|woff2?|ttf|otf|svg|lock)$|^scripts/ci/(check_suppressions\.py|suppressions\.txt)$")
RULES = r"(?: (?!--)[\w/@-]+(?:, ?[\w/@-]+)*)?"
PATTERNS = [
    r"#!?\[(?:allow|expect)\([^)]*\)",
    r"#!?\[cfg_attr\([^]]*?\b(?:allow|expect)\([^)]*\)",
    r"@ts-(?:ignore|expect-error|nocheck)",
    r"(?:eslint|oxlint)-disable(?:-next-line|-line)?" + RULES,
    r"biome-ignore" + RULES,
    r"(?:ruff: )?noqa(?:: ?[A-Z]+\d+(?:, ?[A-Z]+\d+)*)?",
    r"type: ignore(?:\[[\w-]+\])?",
    r"pyright: ignore(?:\[[\w-]+\])?",
    r"pylint: disable=[\w,-]+",
    r"pragma: no cover",
    r"\bnosec\b",
    r"(?:rubocop|standard):(?:disable|todo) [\w/,]+",
    r"shellcheck disable=[\w,]+",
    r"zizmor: ignore\[[\w, -]+\]",
    r"hadolint ignore=[\w,]+",
    r"--ignore DL\d{4}",
    r"nosemgrep",
    r"squawk-ignore(?: [\w-]+(?:, ?[\w-]+)*)?",
    r"(?:gitleaks|betterleaks):allow",
]
# Case-insensitive: `# NOQA` silences as well as `# noqa`.
FOUND = re.compile("|".join(f"(?:{p})" for p in PATTERNS), re.I)


def main():
    os.chdir(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
    allowed = collections.Counter()
    for line in open(LIST):
        line = line.rsplit(" -- ", 1)[0].strip()
        if line and not line.startswith("#"):
            path, found = line.split(" ", 1)
            allowed[(path, found)] += 1
    present = collections.Counter()
    # Uncommitted files too (not ignored ones), so a run before the commit checks what the commit will have
    listed = ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"]
    for path in subprocess.check_output(listed, text=True).split("\0"):
        if not path or SKIP.search(path) or not os.path.isfile(path):
            continue
        try:
            text = open(path, encoding="utf-8").read()
        except UnicodeDecodeError:
            continue
        for m in FOUND.finditer(text):
            present[(path, re.sub(r"\s+", " ", m.group(0)))] += 1
    failed = False
    for key, n in sorted((present - allowed).items()):
        failed = True
        print(f"{key[0]}: a new `{key[1]}` ({n}). Fix what it silences, or add `{key[0]} {key[1]} -- <why>` to {LIST}.", file=sys.stderr)
    for key, n in sorted((allowed - present).items()):
        failed = True
        print(f"{LIST}: `{key[0]} {key[1]}` is listed but gone ({n}): delete its line.", file=sys.stderr)
    if failed:
        return 1
    print(f"Suppressions: {sum(present.values())}, each listed with its reason in {LIST}.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
