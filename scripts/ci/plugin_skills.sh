#!/usr/bin/env bash
# Pre-commit: keep plugin/skills/ and the plugin files generated from the docs pages (frontend/scripts/skills.mjs), so
# a docs change never reaches CI with them out of date (CI's `skills.mjs --check` failed on #424, #434 and #435).
# It regenerates and stages them. Lefthook hides a partly staged file's unstaged changes while the hook runs, so they're
# generated from what's committed; run any other way with unstaged changes, it only checks and says what to run.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
inputs=(frontend/content/docs frontend/scripts/skills.mjs frontend/scripts/docs-source.mjs
  frontend/scripts/cli-version.mjs frontend/public/favicon.svg plugin .claude-plugin)
outputs=(plugin .claude-plugin)
if ! git diff --quiet -- "${inputs[@]}"; then
  node frontend/scripts/skills.mjs --check >/dev/null 2>&1 && exit 0
  echo "plugin skills: out of date, and the docs or plugin files have unstaged changes, so they weren't regenerated." >&2
  echo "Stage those changes (or stash them), or run: (cd frontend && node scripts/skills.mjs) && git add plugin .claude-plugin" >&2
  exit 1
fi
node frontend/scripts/skills.mjs >/dev/null
git add -- "${outputs[@]}"
