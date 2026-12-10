#!/usr/bin/env bash
# The visual job's two halves, unpacked into one tree for one VisualCI build: visual-capture's (the site's and the
# app's screenshots, site files, link-preview cards and the CLI) and visual-gallery's (the gallery's screenshots and the
# component snapshots). Fails, unpacking nothing, when either half has no screenshots, since a missing half would reach
# VisualCI as removed snapshots waiting for review, or when both have the same file, which one would overwrite unseen.
#
#   scripts/ci/unpack_visual.sh <capture.tgz> <gallery.tgz>    (from the checkout's root)
set -euo pipefail

capture=${1:?the capture tarball}
gallery=${2:?the gallery tarball}
lists=$(mktemp -d)
trap 'rm -rf "$lists"' EXIT

for half in capture gallery; do
  tar tzf "${!half}" | grep -v '/$' | sort >"$lists/$half" || true
  if ! grep -q '^tmp/visual/screenshots/.' "$lists/$half"; then
    echo "::error title=No $half screenshots::${!half} has no screenshots: the visual-$half job sent nothing to send."
    exit 1
  fi
done
both=$(comm -12 "$lists/capture" "$lists/gallery")
if [ -n "$both" ]; then
  echo "::error title=Both halves have the same file::visual-capture and visual-gallery both made: $(echo "$both" | head -5 | paste -sd ' ')"
  exit 1
fi
tar xzf "$capture"
tar xzf "$gallery"
echo "$(wc -l <"$lists/capture") files from visual-capture, $(wc -l <"$lists/gallery") from visual-gallery"
