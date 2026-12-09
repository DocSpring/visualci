#!/usr/bin/env python3
"""The Markdown agents read as it is, hard-wrapped at 120 (frontend/public/install.md and ci.md, served at
visualci.com/install.md): a line past 120 fails, outside code blocks and tables. An edit that adds a sentence to a
wrapped paragraph leaves a line of 200 or more beside a short one, which reads as ragged in an agent's view and on
GitHub (9 Dec 2026, the visualci coordinator). Rewrap the paragraph. The docs pages are one line per paragraph and
aren't checked.

    scripts/ci/check_md_width.py [file ...]   the files given (the pre-commit hook's), else every wrapped file
"""
import glob
import sys

WIDTH = 120
WRAPPED = "frontend/public/*.md"


def long_lines(path):
    fence = False
    with open(path, encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            line = line.rstrip("\n")
            if line.lstrip().startswith("```"):
                fence = not fence
                continue
            if fence or line.lstrip().startswith("|"):
                continue
            if len(line) > WIDTH:
                yield number, len(line)


def main(args):
    wrapped = set(glob.glob(WRAPPED))
    files = sorted(f for f in args if f in wrapped) if args else sorted(wrapped)
    problems = [(f, n, length) for f in files for n, length in long_lines(f)]
    for f, n, length in problems:
        print(f"{f}:{n}: {length} characters, past {WIDTH}: rewrap the paragraph")
    if not args:
        print(f"Markdown width: {len(files)} wrapped files checked.")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
