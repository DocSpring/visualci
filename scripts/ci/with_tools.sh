#!/usr/bin/env bash
# Runs a git hook's command (lefthook.yml) with the tools mise.toml pins on PATH (typos, betterleaks, oxlint,
# actionlint and the rest), so a plain `git commit` finds them where the shell doesn't activate mise, as an agent's
# non-interactive shell doesn't. Without them the hook failed and commits skipped it with --no-verify, secret scan
# included (9 Dec 2026). lefthook's own `rc` didn't reach the commands' shell, hence this wrapper.
#   scripts/ci/with_tools.sh <command> [args...]
set -euo pipefail
if command -v mise >/dev/null 2>&1; then
  eval "$(mise env -s bash)"
fi
exec "$@"
