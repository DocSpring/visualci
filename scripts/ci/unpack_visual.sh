#!/usr/bin/env bash
# The visual job's parts, unpacked into one tree for one VisualCI build: the two visual-capture jobs' (the 1x job's
# site and app screenshots, site files, link-preview cards and the CLI; the 2x job's app screenshots) and
# visual-gallery's (the gallery's screenshots and the component snapshots). Fails, unpacking nothing, when a part has
# no screenshots, since a missing part would reach VisualCI as removed snapshots waiting for review, or when two parts
# have the same file, which one would overwrite unseen.
#
#   scripts/ci/unpack_visual.sh <part.tgz>...    (from the checkout's root)
set -euo pipefail

[ $# -ge 2 ] || { echo "unpack_visual.sh: give every part's tarball (two or more)" >&2; exit 2; }
lists=$(mktemp -d)
trap 'rm -rf "$lists"' EXIT

i=0
for part in "$@"; do
  i=$((i + 1))
  tar tzf "$part" | grep -v '/$' | sort >"$lists/$i" || true
  if ! grep -q '^tmp/visual/screenshots/.' "$lists/$i"; then
    echo "::error title=No screenshots in a part::$part has no screenshots: its job sent nothing to send."
    exit 1
  fi
done
both=$(sort "$lists"/* | uniq -d)
if [ -n "$both" ]; then
  echo "::error title=Two parts have the same file::$(echo "$both" | head -5 | paste -sd ' ')"
  exit 1
fi
i=0
for part in "$@"; do
  i=$((i + 1))
  tar xzf "$part"
  echo "$(wc -l <"$lists/$i") files from $part"
done
