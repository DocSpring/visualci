#!/usr/bin/env bash
# ShellCheck on every shell script in the repository (each tracked file whose first line is a sh/bash shebang, and
# every *.sh), at warning level and up. Run by CI's security job, and by the pre-commit hook on just the staged files it
# names (`scripts/ci/shellcheck.sh <file>...`). mise.toml pins ShellCheck.
# GitHub Actions' run: scripts are actionlint's (it runs ShellCheck on them), and the CircleCI orb's are
# scripts/ci/check_orb.py's.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
files=()
while IFS= read -r -d '' f; do
  [ -f "$f" ] || continue
  case $f in
    *.sh) files+=("$f") ;;
    *)
      first=
      IFS= read -r first <"$f" || true
      [[ $first =~ ^\#!.*[/\ ](bash|dash|sh)([[:space:]]|$) ]] && files+=("$f")
      ;;
  esac
done < <(if [ $# -gt 0 ]; then printf '%s\0' "$@"; else git ls-files -z; fi)
[ ${#files[@]} -gt 0 ] || exit 0
shellcheck --severity=warning "${files[@]}"
echo "ShellCheck: ${#files[@]} scripts clean"
