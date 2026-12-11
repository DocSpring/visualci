#!/usr/bin/env python3
"""`npm publish` of a tarball must name it as a path npm can't mistake for a GitHub repository: `./packs/x.tgz`, an
absolute path or a variable. npm 11 reads `packs/visualci-core-0.1.0.tgz` as GitHub shorthand (owner `packs`) and runs
git ls-remote on ssh://git@github.com/packs/..., which stopped the first publish of the JS packages (11 Dec 2026, #763).

    scripts/ci/check_npm_publish.py   every workflow, script and Markdown file git tracks
"""
import re
import subprocess
import sys

PUBLISH = re.compile(r"\bnpm publish\s+(\S+)")
SAFE = ("./", "../", "/", "~", "$")
# Its tests hold the wrong form on purpose
EXAMPLES = {"scripts/ci/test_check_npm_publish.py"}


def bare_tarballs(text):
    """Each (line number, argument) where `npm publish` is given a bare relative path to a tarball."""
    for number, line in enumerate(text.splitlines(), 1):
        for match in PUBLISH.finditer(line):
            arg = match.group(1).strip("\"'`")
            if arg.endswith(".tgz") and not arg.startswith(SAFE):
                yield number, arg


def main():
    files = subprocess.check_output(
        ["git", "ls-files", "*.yml", "*.yaml", "*.sh", "*.md", "*.mjs", "*.py"], text=True
    ).split()
    problems = []
    for path in (f for f in files if f not in EXAMPLES):
        try:
            text = open(path, encoding="utf-8").read()
        except (OSError, UnicodeDecodeError):
            continue
        problems += [(path, n, arg) for n, arg in bare_tarballs(text)]
    for path, n, arg in problems:
        print(f"{path}:{n}: npm publish {arg}: write ./{arg}, or npm 11 reads it as a GitHub repository")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
