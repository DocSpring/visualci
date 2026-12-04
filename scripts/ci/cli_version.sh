#!/bin/sh
# Fails when the CLI (crates/visualci-cli or crates/visualci-core) changed since its last release and the workspace
# version in Cargo.toml still names that release. Bump the version (Cargo.toml and Cargo.lock): CI on main then
# releases it (.github/workflows/release.yml), so the docs never describe a CLI nobody can download.
# Also fails when the GitHub Action's or the orb's default `version` isn't the workspace version: users pin the action
# as @v0, which the release moves, so its default must install the CLI released with it.
set -eu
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
last=$(git tag --list 'v[0-9]*.[0-9]*.[0-9]*' --sort=-version:refname | head -1)
if [ -z "$last" ]; then
  echo "No CLI release yet; v$version will be the first."
  exit 0
fi
if [ "v$version" != "$last" ]; then
  echo "v$version isn't released yet (last: $last); it will be once CI passes on main."
  exit 0
fi
if git diff --quiet "$last" HEAD -- crates/visualci-cli crates/visualci-core; then
  echo "The CLI hasn't changed since $last."
  exit 0
fi
echo "The CLI changed since $last, but Cargo.toml's workspace version is still $version." >&2
echo "Bump it (and Cargo.lock's visualci-* entries); CI on main then releases the new version." >&2
git diff --stat "$last" HEAD -- crates/visualci-cli crates/visualci-core >&2
exit 1
