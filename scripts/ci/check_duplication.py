#!/usr/bin/env python3
"""Duplicated code only goes down (sc-9611): jscpd (.jscpd.json: source files only, leaving out generated files,
fixtures, goldens and migrations) counts the lines in copy-pasted blocks, and this fails when there are more than
scripts/ci/duplication.txt allows.

The allowance is the count plus a margin of 100 lines, rounded up to the next hundred, so branches open at the same
time and the odd short copy still fit. A change that pushes past it fails: share the code instead of copying it
(`jscpd --reporters console .` lists every clone). When the count falls far enough that the allowance would be a
hundred lower, the check says to lower the line (a notice, not a failure: two pull requests lowering it at once would
otherwise leave main failing). Never raise it to make room.

  scripts/ci/check_duplication.py   (mise.toml pins jscpd)
"""

import json
import os
import subprocess
import sys

ALLOWED = "scripts/ci/duplication.txt"
REPORT = "target/jscpd/jscpd-report.json"
MARGIN = 100


def allowance(lines):
    """The allowance for this many duplicated lines: the margin added, rounded up to the next hundred."""
    return -(-(lines + MARGIN) // 100) * 100


def read_allowed(path):
    for line in open(path):
        line = line.split("#", 1)[0].strip()
        if line:
            return int(line)
    raise ValueError(f"{path} has no count")


def verdict(lines, allowed):
    """(failures, notices) for this many duplicated lines against the allowance."""
    if lines > allowed:
        return [
            f"{lines} duplicated lines, more than {allowed} ({ALLOWED}). Share the code instead of copying it "
            "(`jscpd --reporters console .` lists every clone); never raise the allowance."
        ], []
    if allowance(lines) < allowed:
        return [], [f"{lines} duplicated lines: lower {ALLOWED} from {allowed} to {allowance(lines)}."]
    return [], []


def main():
    os.chdir(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
    # A report from an earlier run is never read as this one's.
    if os.path.exists(REPORT):
        os.remove(REPORT)
    run = subprocess.run(["jscpd", "."], capture_output=True, text=True)
    if run.returncode != 0:
        print(run.stdout + run.stderr, file=sys.stderr)
        print(f"jscpd failed (exit {run.returncode})", file=sys.stderr)
        return 1
    if not os.path.exists(REPORT):
        print(run.stdout + run.stderr, file=sys.stderr)
        print(f"jscpd wrote no {REPORT}: did .jscpd.json's output change?", file=sys.stderr)
        return 1
    total = json.load(open(REPORT))["statistics"]["total"]
    failed, notices = verdict(total["duplicatedLines"], read_allowed(ALLOWED))
    for notice in notices:
        print(f"::notice::{notice}")
    for message in failed:
        print(message, file=sys.stderr)
    if failed:
        return 1
    print(f"Duplication: {total['duplicatedLines']} lines in {total['clones']} clones ({total['percentage']:.1f}%).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
