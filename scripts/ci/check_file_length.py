#!/usr/bin/env python3
"""Source files stay short enough to read whole (sc-9611): at most 500 lines, 1,000 for tests and migrations.

Files that were already longer when this check arrived are listed in scripts/ci/file_lengths.txt, each with its own cap
(its length then, rounded up to the next hundred, so branches open at the time still fit). Such a file can't grow past
its cap: split it instead. Caps only go down: when a file shrinks into a lower hundred, its cap is lowered to match,
and when one is split below the limit, its line is deleted. Given files (the pre-commit hook names the staged ones),
the check fails until that's done, so whoever touches a shrunk file lowers its cap. Over every file (CI) it's a notice:
two pull requests that shrink the same file can each pass alone, and the merge queue tests them together. Never raise
a cap to make room.

  scripts/ci/check_file_length.py [<file>...]   (no files: every file git tracks or would add)
"""

import os
import re
import subprocess
import sys

CODE = re.compile(r"\.(rs|ts|tsx|js|mjs|cjs|jsx|py|rb|sh|astro|vue|svelte|css|scss)$")
LONGER = re.compile(r"(^|/)(tests?|spec|e2e)/|[._-](test|spec)\.[a-z]+$|_test\.[a-z]+$|(^|/)test_[^/]+\.py$|^app/database/migrations/")
LIMIT, LONGER_LIMIT = 500, 1000
CAPS = "scripts/ci/file_lengths.txt"


def rounded(lines):
    return -(-lines // 100) * 100


def limit(path):
    return LONGER_LIMIT if LONGER.search(path) else LIMIT


def main(args):
    os.chdir(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
    caps = {}
    for line in open(CAPS):
        line = line.split("#", 1)[0].strip()
        if line:
            path, cap = line.rsplit(None, 1)
            caps[path] = int(cap)
    tracked = subprocess.check_output(
        # Uncommitted files too (not ignored ones), so a run before the commit checks what the commit will have
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"], text=True
    ).split("\0")
    paths = args or tracked
    failed, notices = [], []
    # Lowering a cap fails only for the files named (a commit's own); over every file it's a notice
    lower = failed if args else notices
    checked = 0
    for path in paths:
        if not CODE.search(path) or not os.path.isfile(path):
            continue
        checked += 1
        with open(path, "rb") as f:
            lines = f.read().count(b"\n")
        cap = max(limit(path), caps.get(path, 0))
        if lines > cap:
            how = f"its cap in {CAPS}" if path in caps else "the limit"
            hint = "" if path in caps else f" (A capped file you renamed: move its line in {CAPS} to the new path.)"
            failed.append(f"{path}: {lines} lines, over {how} ({cap}). Split it (never raise the cap).{hint}")
        elif path in caps and lines <= limit(path):
            lower.append(f"{path}: {lines} lines, within the limit now: delete its line in {CAPS}.")
        elif path in caps and rounded(lines) < caps[path]:
            # A ratchet: a cap only goes down, so lines a split frees can't fill up again.
            lower.append(f"{path}: {lines} lines: lower its cap in {CAPS} from {caps[path]} to {rounded(lines)}.")
    if not args:
        failed += [f"{CAPS}: {p} isn't a tracked file any more: delete its line." for p in caps if p not in tracked]
    for message in notices:
        print(f"notice: {message}")
    for message in failed:
        print(message, file=sys.stderr)
    if failed:
        return 1
    print(f"File length: {checked} files checked, {len(caps)} with their own caps.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
