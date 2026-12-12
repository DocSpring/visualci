#!/usr/bin/env bash
# Pre-commit: keep plugin/skills/ and the plugin files generated from the docs pages (frontend/scripts/skills.mjs), so
# a docs change never reaches CI with them out of date (CI's `skills.mjs --check` failed on #424, #434 and #435).
#
# When a staged file is one the generator reads or writes, it generates them from a copy of the index (what's being
# committed, not unstaged edits or untracked pages), then writes the result to the working tree and stages it.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
inputs=(frontend/content/docs frontend/scripts/skills.mjs frontend/scripts/docs-source.mjs
  frontend/scripts/cli-version.mjs frontend/scripts/pricing.mjs frontend/src/lib/pricing.json frontend/public/favicon.svg)
outputs=(plugin .claude-plugin .cursor-plugin gemini-extension.json GEMINI.md)
if [ -z "$(git diff --cached --name-only -- "${inputs[@]}" "${outputs[@]}")" ]; then
  exit 0
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
git ls-files -z -- "${inputs[@]}" "${outputs[@]}" | git checkout-index -z --stdin --prefix="$tmp/"
node "$tmp/frontend/scripts/skills.mjs" >/dev/null
# What the generator left under the outputs, against what the index has there
generated=$(cd "$tmp" && find "${outputs[@]}" -type f 2>/dev/null | sort)
tracked=$(git ls-files -- "${outputs[@]}" | sort)
while IFS= read -r path; do
  [ -n "$path" ] || continue
  if ! cmp -s "$tmp/$path" <(git show ":$path" 2>/dev/null); then
    mkdir -p "$(dirname "$path")"
    cp "$tmp/$path" "$path"
    git add -- "$path"
  fi
done <<<"$generated"
while IFS= read -r path; do
  [ -n "$path" ] || continue
  if [ ! -e "$tmp/$path" ]; then
    git rm -q --cached --ignore-unmatch -- "$path"
    rm -f -- "$path"
    rmdir -p --ignore-fail-on-non-empty -- "$(dirname "$path")" 2>/dev/null || true
  fi
done <<<"$(comm -13 <(printf '%s\n' "$generated") <(printf '%s\n' "$tracked"))"
