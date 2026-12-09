#!/bin/sh
# Fails when the CLI (its crates: cli_paths.txt) changed since its last release and the workspace
# version in Cargo.toml still names that release. Bump the version (Cargo.toml and Cargo.lock): CI on main then
# releases it (.github/workflows/release.yml), so the docs never describe a CLI nobody can download.
# Also fails when the GitHub Action's or the orb's default `version` isn't the workspace version: users pin the action
# as @v0, which the release moves, so its default must install the CLI released with it.
set -eu
# A git diff limited to the CLI's crates (cli_paths.txt): `cli_diff <git diff options and commits>`
paths=$(dirname "$0")/cli_paths.txt
# Without the list, the diffs below would take the whole repository
[ -s "$paths" ] || { echo "$paths is missing" >&2; exit 1; }
cli_diff() { grep -v '^#' "$paths" | xargs git diff "$@" --; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
stale=0
action=$(awk '/^  version:/{f=1} f && /default:/{gsub(/[" ]/,"",$2); print $2; exit}' clients/github-action/action.yml)
if [ "$action" != "$version" ]; then
  echo "clients/github-action/action.yml's version default is $action, not the workspace version $version." >&2
  stale=1
fi
for orb in $(grep -n 'default: "[0-9]*\.[0-9]*\.[0-9]*"' clients/circleci-orb/orb.yml | sed 's/.*default: "\(.*\)"/\1/'); do
  if [ "$orb" != "$version" ]; then
    echo "clients/circleci-orb/orb.yml has a version default $orb, not the workspace version $version." >&2
    stale=1
  fi
done
[ "$stale" = 0 ] || exit 1
# A change to the CLI since the base needs a version above the base's, or the base's own version while that isn't
# released. The tag check below can't see two changes at one version: each passed as "not released yet", and the
# second's changes shipped under a version already released without them (#504 and #438, 8 Dec 2026). The base is
# CI's BASE (the pull request's base, the merge group's base or the push's previous commit; empty: none), or outside CI
# where this branch left origin/main.
if [ -n "${GITHUB_ACTIONS-}" ] || [ -n "${BASE+set}" ]; then
  base=${BASE-}
else
  base=$(git merge-base origin/main HEAD 2>/dev/null) || base=
fi
[ "$base" != 0000000000000000000000000000000000000000 ] || base=
if [ -n "$base" ] && ! git cat-file -e "$base^{commit}" 2>/dev/null; then
  # Never skip the rule quietly: a shallower checkout would turn it off.
  echo "The base $base isn't in this clone: fetch it (actions/checkout's fetch-depth: 0)." >&2
  exit 1
fi
# sort -V puts 0.3.0-rc.1 above 0.3.0, unlike semver; the CLI has no pre-release versions.
if [ -n "$base" ] && ! cli_diff --quiet "$base" HEAD; then
  was=$(git show "$base:Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)
  # The base's own version, not released yet, takes this change too: it ships in that release with the change that
  # bumped it. Two queued pull requests changing the CLI used to race for one number (9 of the merge queue's 17
  # failed runs on 7-8 Dec), though neither number had shipped. Once v$was is released, the change needs a new one;
  # a release between this check and the merge is caught by main's own run of this check, or after that by
  # release.yml's version job, whose bump job opens the pull request that releases the change.
  if [ "$was" = "$version" ] && [ -z "$(git tag --list "v$was")" ]; then
    echo "The CLI changed since the base ($base); it ships in v$version with the base's own change (not released yet)."
  elif [ "$was" = "$version" ] || [ "$(printf '%s\n%s\n' "$was" "$version" | sort -V | tail -1)" != "$version" ]; then
    echo "The CLI changed since the base ($base), but Cargo.toml's workspace version $version isn't above the" >&2
    echo "base's $was. Bump it past $was (Cargo.toml, Cargo.lock's visualci-* entries, and the action's and the" >&2
    if [ "$was" = "$version" ]; then
      echo "orb's version defaults): v$was is released already, without this change." >&2
    else
      echo "orb's version defaults): another change has that version already, released or not." >&2
    fi
    cli_diff --stat "$base" HEAD >&2
    exit 1
  fi
fi
last=$(git tag --list 'v[0-9]*.[0-9]*.[0-9]*' --sort=-version:refname | head -1)
if [ -z "$last" ]; then
  echo "No CLI release yet; v$version will be the first."
  exit 0
fi
if [ "v$version" != "$last" ]; then
  echo "v$version isn't released yet (last: $last); it will be once CI passes on main."
  exit 0
fi
if cli_diff --quiet "$last" HEAD; then
  echo "The CLI hasn't changed since $last."
  exit 0
fi
echo "The CLI changed since $last, but Cargo.toml's workspace version is still $version." >&2
echo "Bump it (and Cargo.lock's visualci-* entries); CI on main then releases the new version." >&2
cli_diff --stat "$last" HEAD >&2
exit 1
