#!/usr/bin/env bash
# Warns, as a branch is pushed (lefthook's pre-push), when it doesn't merge cleanly into main: GitHub starts no
# pull_request run for a pull request that conflicts with its base, so its CI never reports, and nothing says why.
# #838 waited 45 minutes for runs that never started on 12 Dec 2026 (sc-12748). It only warns: the push goes ahead, and
# a branch with no pull request yet can be fixed before one opens.
#
#   scripts/agents/main-conflicts.sh      (from a checkout; any failure to check says so and passes)
#
# Tests: scripts/agents/test_main_conflicts.py.
set -uo pipefail

branch=$(git symbolic-ref -q --short HEAD) || exit 0
[ "$branch" != main ] || exit 0
if ! git fetch -q origin main 2>/dev/null; then
  echo "main-conflicts: couldn't fetch origin/main, so whether $branch merges into it wasn't checked" >&2
  exit 0
fi
out=$(git merge-tree --write-tree --name-only origin/main HEAD 2>&1)
case $? in
  0) exit 0 ;;
  1) ;;
  *)
    echo "main-conflicts: git merge-tree couldn't compare $branch with origin/main: $out" >&2
    exit 0
    ;;
esac
# The tree's id, then the conflicted files, then a blank line and git's messages
files=$(printf '%s\n' "$out" | sed -n '2,/^$/p' | sed '/^$/d')
cat >&2 <<EOF

WARNING: $branch conflicts with main, so GitHub won't run CI on its pull request until it's rebased.
Conflicted: $(printf '%s\n' "$files" | paste -sd ' ' -)
Rebase on main, resolve them, and push again:  git fetch origin main && git rebase origin/main

EOF
exit 0
