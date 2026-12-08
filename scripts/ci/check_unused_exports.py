#!/usr/bin/env python3
"""Unused exports only go down (sc-9611): Knip reports each package's unused exports and exported types without failing
on them, and this fails when a package has more than its count in scripts/ci/unused_exports.txt.

Run after each package's install (and the gallery's build), with the same pinned Knip as CI's own Knip steps. A
package that the root knip.jsonc lists as a workspace is counted from one Knip run at the root, so that it sees what the
others import from it; any other package from a run in its own directory. A new unused export fails: use it, stop exporting it, or delete it. Counts only go down: when a package has
fewer than its line says, the check says to lower it (a notice, not a failure: two pull requests that each remove one
and lower the line would otherwise leave main failing once both merge). Never raise a count to make room.

  scripts/ci/check_unused_exports.py <package dir>...   (from the repository's root)
"""

import json
import os
import subprocess
import sys

KNIP = "knip@6.49.0"
COUNTS = "scripts/ci/unused_exports.txt"
KINDS = ("exports", "types")


def read_counts(path):
    counts = {}
    for line in open(path):
        line = line.split("#", 1)[0].strip()
        if line:
            package, exports, types = line.split()
            counts[package] = {"exports": int(exports), "types": int(types)}
    return counts


def found(report, package=None):
    """Knip's JSON report (the last line starting with `{`: plugins can print warnings first): each kind's names, only
    in `package`'s files when it's given (a run at the root covers several)."""
    lines = [l for l in report.splitlines() if l.startswith("{")]
    if not lines:
        raise ValueError("Knip printed no JSON report")
    issues = json.loads(lines[-1])["issues"]
    if package is not None:
        issues = [i for i in issues if i["file"].startswith(package + "/")]
    return {k: [f"{i['file']}: {e['name']}" for i in issues for e in i.get(k, [])] for k in KINDS}


def root_workspaces(text):
    """The packages the root knip.jsonc lists as workspaces (its comments are whole lines)."""
    config = json.loads("\n".join(l for l in text.splitlines() if not l.lstrip().startswith("//")))
    return {w for w in config.get("workspaces", {}) if w != "."}


def verdict(package, names, allowed):
    """The failures and notices for one package: its names of each kind against its allowed counts (None: no line)."""
    if allowed is None:
        have = " ".join(str(len(names[k])) for k in KINDS)
        return [f"{package}: no line in {COUNTS}: add `{package} {have}`."], []
    failed, notices = [], []
    for k in KINDS:
        n, cap = len(names[k]), allowed[k]
        if n > cap:
            listed = "\n".join(f"  {name}" for name in names[k])
            failed.append(
                f"{package}: {n} unused {k}, more than {cap} ({COUNTS}). Use, unexport or delete the new one "
                f"(never raise the count). Every unused one now:\n{listed}"
            )
        elif n < cap:
            notices.append(f"{package}: {n} unused {k}: lower its {k} count in {COUNTS} from {cap} to {n}.")
    return failed, notices


def main(packages):
    root = subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip()
    os.chdir(root)
    counts = read_counts(COUNTS)
    shared = root_workspaces(open("knip.jsonc").read()) if os.path.exists("knip.jsonc") else set()
    runs = {}
    failed = []
    for package in (p.rstrip("/") for p in packages):
        where = "." if package in shared else package
        if where not in runs:
            runs[where] = subprocess.run(
                ["pnpm", "dlx", KNIP, "--no-progress", "--include", "exports,types", "--reporter", "json"],
                cwd=where,
                capture_output=True,
                text=True,
            )
        run = runs[where]
        if run.returncode not in (0, 1):
            print(run.stdout + run.stderr, file=sys.stderr)
            failed.append(f"{package}: Knip failed (exit {run.returncode})")
            continue
        try:
            names = found(run.stdout, package if where == "." else None)
        except ValueError as e:
            print(run.stdout + run.stderr, file=sys.stderr)
            failed.append(f"{package}: {e}")
            continue
        mine, notices = verdict(package, names, counts.get(package))
        failed += mine
        for notice in notices:
            # A GitHub Actions notice, shown on the run's summary.
            print(f"::notice::{notice}")
        if not mine:
            print(f"{package}: {len(names['exports'])} unused exports, {len(names['types'])} unused types.")
    for message in failed:
        print(message, file=sys.stderr)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
