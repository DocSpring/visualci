# shellcheck shell=bash
# Sourced by the scripts behind CI's jobs (security.sh, lint.sh, migrations.sh), which `mise run ci` runs too, so a
# check runs the same way on a laptop as in CI. Each `check` runs one command and goes on after a failure, so one run
# names every check that failed; `checks_done` exits 1 if any did. In GitHub Actions each check is a log group.
#
# base_commit: the commit to compare with, for the checks that look at what a change adds. CI sets BASE (the pull
# request's base or the push's previous commit; empty, all zeros or missing: then there's none); outside CI, with BASE
# unset, it's where this branch left origin/main.
failed=()

check() {
  local name=$1
  shift
  if [ -n "${GITHUB_ACTIONS-}" ]; then echo "::group::$name"; else printf '\n== %s\n' "$name"; fi
  "$@"
  local status=$?
  [ -n "${GITHUB_ACTIONS-}" ] && echo "::endgroup::"
  if [ $status -ne 0 ]; then
    failed+=("$name")
    if [ -n "${GITHUB_ACTIONS-}" ]; then echo "::error::$name failed (exit $status)"; else echo "FAILED: $name (exit $status)"; fi
  fi
}

checks_done() {
  if [ ${#failed[@]} -gt 0 ]; then
    local list
    list=$(printf '%s, ' "${failed[@]}")
    printf '\n%d failed: %s\n' ${#failed[@]} "${list%, }"
    exit 1
  fi
  printf '\nall passed\n'
}

base_commit() {
  local base
  # In CI the workflow's BASE is the answer even when it's empty or missing (a manual run): there's no base then, and
  # the checks look at every file. Only outside CI does an unset BASE mean "where this branch left origin/main".
  if [ -z "${GITHUB_ACTIONS-}" ] && [ -z "${BASE+set}" ]; then
    base=$(git merge-base origin/main HEAD 2>/dev/null) || base=
  else
    base=${BASE-}
  fi
  if [ -n "$base" ] && [ "$base" != 0000000000000000000000000000000000000000 ] && git cat-file -e "$base^{commit}" 2>/dev/null; then
    echo "$base"
  fi
}
