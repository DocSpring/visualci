#!/usr/bin/env python3
"""Crates released in step have the same version in Cargo.lock: python3 scripts/ci/check_lockstep.py [Cargo.lock]

rmcp asks for `rmcp-macros ^<its own version>`, so Cargo may pick a newer macros crate than rmcp. A newer
rmcp-macros can expand to code only the matching rmcp has: rmcp 3.12.1 with rmcp-macros 3.13.0 failed to compile on
`reject_cursor` (#907). Renovate tracks only rmcp (the macros crate comes in through Cargo.lock), so this catches it.
"""

import sys
import tomllib

# Each pair: the crate, and the crate it must match.
PAIRS = [("rmcp", "rmcp-macros")]


def mismatches(lock):
    versions = {}
    for package in lock.get("package", []):
        versions.setdefault(package["name"], set()).add(package["version"])
    found = []
    for crate, follower in PAIRS:
        if crate in versions and follower in versions and versions[crate] != versions[follower]:
            found.append((crate, sorted(versions[crate]), follower, sorted(versions[follower])))
    return found


def main(path="Cargo.lock"):
    with open(path, "rb") as f:
        found = mismatches(tomllib.load(f))
    for crate, theirs, follower, its in found:
        want = theirs[-1]
        print(
            f"{path}: {crate} {', '.join(theirs)} with {follower} {', '.join(its)}. They're released together, and "
            f"{follower} must match: cargo update -p {follower} --precise {want}"
        )
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
