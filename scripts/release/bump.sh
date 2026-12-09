#!/usr/bin/env bash
# Set the CLI's version everywhere it's pinned (AGENTS.md, "A change to the CLI"): the workspace version in Cargo.toml,
# Cargo.lock's visualci-* entries at the old version, and the version defaults of the GitHub Action and the CircleCI orb.
# release.yml runs it to open the bump pull request for a CLI change that reached main under a released version.
#
#   scripts/release/bump.sh <new version>
set -euo pipefail
new=${1:?usage: scripts/release/bump.sh <new version>}
new=${new#v}
[[ "$new" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "bump.sh: $new isn't a CLI version like 0.2.42" >&2; exit 1; }
cd "$(dirname "$0")/../.."
old=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ "$old" != "$new" ] || { echo "bump.sh: the workspace version is $new already" >&2; exit 1; }
OLD=$old NEW=$new python3 -I - <<'PY'
import os, re
old, new = os.environ["OLD"], os.environ["NEW"]

def edit(path, pattern, repl, want):
    with open(path, newline="") as f:
        text = f.read()
    text, n = re.subn(pattern, repl, text, flags=re.M)
    if want(n) is False:
        raise SystemExit(f"bump.sh: {path}: {n} replacements of {old}")
    with open(path, "w", newline="") as f:
        f.write(text)

q = re.escape(old)
edit("Cargo.toml", rf'^version = "{q}"$', f'version = "{new}"', lambda n: n == 1)
edit("Cargo.lock", rf'^(name = "visualci-[a-z-]+"\nversion = ")({q})"$', rf'\g<1>{new}"', lambda n: n >= 1)
edit("clients/github-action/action.yml", rf'^(\s+default: )"{q}"$', rf'\g<1>"{new}"', lambda n: n == 1)
edit("clients/circleci-orb/orb.yml", rf'^(\s+default: )"{q}"$', rf'\g<1>"{new}"', lambda n: n >= 1)
PY
echo "The CLI's version is $new (was $old)."
