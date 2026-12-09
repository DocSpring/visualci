#!/usr/bin/env python3
"""Every CI job that runs on a pull request must pass before it merges: main's ruleset requires it (sc-9611).

A job missing from the ruleset's required checks can be red and still merge (#589 went into the merge queue with
`clients` failing, 9 Dec 2026). This compares .github/workflows/ci.yml with the required checks of main's rules and
fails on drift:

- every job that runs on pull requests is required by its name, save a matrix job;
- a matrix job's checks are named per entry ("action-container (ghcr.io/…@sha256:…)", renamed by each digest bump, and
  one unexpanded name when the job is skipped), so the gate job `matrices` needs each one, and the gate is required.

Jobs that run only on main (`github.ref == 'refs/heads/main'`) are left out. A job the change adds (one not in
`--base`'s ci.yml) needn't be required yet: it can't be until it's on main, so add it to the ruleset once it merges.

  scripts/ci/check_required_checks.py [--base <commit>] [--rules-file rules.json]

The rules come from `gh api repos/DocSpring/visualci/rules/branches/main` (GH_TOKEN in CI), or `--rules-file`.
"""

import argparse
import json
import re
import subprocess
import sys

WORKFLOW = ".github/workflows/ci.yml"
GATE = "matrices"
MAIN_ONLY = re.compile(r"github\.ref == 'refs/heads/main'")


def main_only(condition):
    """Whether a job's `if` keeps it to main: it names main's ref, and allows nothing else (no `||`)."""
    return bool(MAIN_ONLY.search(condition)) and "||" not in condition


def jobs(text):
    """Each job of a workflow: {name: {"if": str, "matrix": bool, "needs": [str]}}, read without a YAML library."""
    out, current, in_jobs, needs_list = {}, None, False, False
    for line in text.splitlines():
        if line.lstrip().startswith("#") or not line.strip():
            continue
        line = re.sub(r"\s+#.*$", "", line)
        if re.match(r"^\S", line):
            in_jobs, current = line.rstrip() == "jobs:", None
            continue
        if not in_jobs:
            continue
        head = re.match(r"^  ([A-Za-z0-9_-]+):\s*$", line)
        if head:
            current = out.setdefault(head.group(1), {"if": "", "matrix": False, "needs": []})
            needs_list = False
            continue
        if current is None:
            continue
        key = re.match(r"^    ([a-z-]+):\s*(.*)$", line)
        if key:
            name, value = key.groups()
            needs_list = name == "needs" and value == ""
            if name == "if":
                current["if"] = value
            elif name == "strategy":
                current["matrix"] = True
            elif name == "needs" and value:
                current["needs"] = [n.strip() for n in value.strip("[]").split(",") if n.strip()]
            continue
        item = re.match(r"^      - ([A-Za-z0-9_-]+)\s*$", line)
        if needs_list and item:
            current["needs"].append(item.group(1))
        elif re.match(r"^    \S", line):
            needs_list = False
    return out


def required(rules):
    """The contexts of every required_status_checks rule."""
    return {
        c["context"]
        for rule in rules
        if rule.get("type") == "required_status_checks"
        for c in rule.get("parameters", {}).get("required_status_checks", [])
    }


def problems(workflow, rules, base_workflow=None):
    """What's wrong, one line each: empty when the ruleset requires every pull request job."""
    all_jobs = jobs(workflow)
    on_main = set(jobs(base_workflow)) if base_workflow is not None else set(all_jobs)
    have = required(rules)
    if not all_jobs:
        return [f"no jobs read from {WORKFLOW}: the check can't tell what's required"]
    pr_jobs = {n: j for n, j in all_jobs.items() if not main_only(j["if"])}
    out = []
    if GATE not in pr_jobs:
        out.append(f"no `{GATE}` job: the matrix jobs' checks can't be required by name")
    gate = pr_jobs.get(GATE)
    for name, job in sorted(pr_jobs.items()):
        if job["matrix"]:
            if gate is None or name not in gate["needs"]:
                out.append(f"{name} is a matrix job: add it to the `{GATE}` job's needs (its checks are named per entry)")
        elif name not in have and name in on_main:
            out.append(f"{name} runs on pull requests but main's ruleset doesn't require it: add it to the ruleset")
    if gate is not None:
        stray = sorted(n for n in gate["needs"] if n not in pr_jobs or not pr_jobs[n]["matrix"])
        out += [f"`{GATE}` needs {n}, which isn't a matrix job that runs on pull requests" for n in stray]
    return out


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--base", help="the commit whose ci.yml is on main: jobs added since needn't be required yet")
    parser.add_argument("--rules-file", help="main's rules as JSON, in place of asking GitHub")
    args = parser.parse_args()
    with open(WORKFLOW) as f:
        workflow = f.read()
    base_workflow = None
    if args.base:
        shown = subprocess.run(["git", "show", f"{args.base}:{WORKFLOW}"], capture_output=True, text=True)
        if shown.returncode != 0:
            print(f"couldn't read {WORKFLOW} at {args.base}: {shown.stderr.strip()}", file=sys.stderr)
            return 1
        base_workflow = shown.stdout
    if args.rules_file:
        with open(args.rules_file) as f:
            rules = json.load(f)
    else:
        fetched = subprocess.run(
            ["gh", "api", "repos/DocSpring/visualci/rules/branches/main?per_page=100"], capture_output=True, text=True
        )
        if fetched.returncode != 0:
            print(f"couldn't read main's rules: {fetched.stderr.strip()}", file=sys.stderr)
            return 1
        rules = json.loads(fetched.stdout)
    found = problems(workflow, rules, base_workflow)
    for line in found:
        print(line, file=sys.stderr)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
