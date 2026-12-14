#!/usr/bin/env bash
# Waits, in a CI job, for another job of the same run to upload an artifact: the app job's first part waits for the
# second part's coverage profiles (scripts/ci/coverage.sh). Exits 0 once the artifact is there, downloaded into <dir>
# when one is given. Exits 1 at once, with
# the other job's reason (its conclusion, its failed step and its URL), when that job ended without it (failed,
# cancelled, skipped) or isn't in the run at all; and when the wait runs out, which a job waiting for a runner can do.
#
#   scripts/ci/wait_artifact.sh <artifact> <the other job's name> [minutes, default 25] [dir]
#
# With <dir>, it downloads the artifact itself (`gh run download`) and tries again within the wait when that fails: the
# API lists an artifact a moment before it can be fetched, and actions/download-artifact, run straight after the
# listing, once answered "Artifact not found" (#917's run 49358505177, 14 Dec 2026).
#
# Needs GH_TOKEN with actions: read. Two requests a look, one look every WAIT_ARTIFACT_INTERVAL seconds (15): the run's
# token allows 1,000 requests an hour for the whole repository, and the other part usually ends first. A request that
# fails or answers nothing (a network timeout, a GitHub error) is a warning, and the next look tries again within the
# same wait (main's run 49347969869 failed on one, 14 Dec 2026). Tests: scripts/ci/test_wait_artifact.py.
set -euo pipefail

artifact=${1:?the artifact to wait for}
job=${2:?the job that uploads it}
minutes=${3:-25}
dir=${4:-}
interval=${WAIT_ARTIFACT_INTERVAL:-15}
run="repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID"

fail() {
  echo "::error title=No $artifact::$1"
  exit 1
}

# `gh api` with its arguments, printing its answer; a failed or empty one is a warning and fails
errors=$(mktemp)
trap 'rm -f "$errors"' EXIT
api() {
  local out
  if out=$(gh api "$@" 2>"$errors") && [ -n "$out" ]; then
    printf '%s\n' "$out"
    return 0
  fi
  echo "::warning title=GitHub API::${1%%\?*} didn't answer ($(head -c 300 "$errors" | tr '\n' ' ')): looking again" >&2
  return 1
}

deadline=$((SECONDS + minutes * 60))
# The next look, or the end of the wait with `$1`
again() {
  [ "$SECONDS" -lt "$deadline" ] || fail "$1"
  sleep "$interval"
}
passed=
status=unknown
url=
while :; do
  if ! count=$(api "$run/artifacts?name=$artifact" --jq '.total_count'); then
    again "$job ($status) hadn't uploaded $artifact after $minutes minutes, and GitHub's API didn't answer: $url"
    continue
  fi
  if [[ $count =~ ^[0-9]+$ ]] && [ "$count" -gt 0 ]; then
    [ -n "$dir" ] || { echo "$artifact is there after ${SECONDS}s"; exit 0; }
    # Into an empty folder each time: gh won't write over a file an earlier try left
    rm -rf "$dir"
    mkdir -p "$dir"
    if gh run download "$GITHUB_RUN_ID" -R "$GITHUB_REPOSITORY" -n "$artifact" -D "$dir" 2>"$errors"; then
      echo "$artifact is there after ${SECONDS}s, downloaded into $dir"
      exit 0
    fi
    echo "::warning title=GitHub API::$artifact is listed but didn't download ($(head -c 300 "$errors" | tr '\n' ' ')): trying again" >&2
    again "$artifact is in the run but didn't download within $minutes minutes"
    continue
  fi
  if ! jobs=$(api "$run/attempts/$GITHUB_RUN_ATTEMPT/jobs?per_page=100"); then
    again "$job ($status) hadn't uploaded $artifact after $minutes minutes, and GitHub's API didn't answer: $url"
    continue
  fi
  # The other job's latest attempt: status, conclusion, failed step and URL, split by the unit separator (a tab is
  # whitespace to read, which would drop an empty field); nothing when the job isn't in the run
  if ! state=$(jq -r --arg job "$job" '
    [.jobs[] | select(.name == $job)] | last // empty |
    [.status, (.conclusion // ""), ([.steps[]? | select(.conclusion == "failure") | .name] | first // ""), .html_url]
    | join("\u001f")' <<<"$jobs"); then
    echo "::warning title=GitHub API::the run's jobs weren't JSON: looking again" >&2
    again "$job ($status) hadn't uploaded $artifact after $minutes minutes, and GitHub's API didn't answer: $url"
    continue
  fi
  [ -n "$state" ] || fail "$job isn't in this run, so it won't upload $artifact"
  IFS=$'\x1f' read -r status conclusion step url <<<"$state"
  if [ "$status" = completed ] && [ "$conclusion" != success ]; then
    fail "$job ended $conclusion${step:+ at step \"$step\"} without uploading $artifact: $url"
  fi
  # A job that passed has uploaded it: the next look finds it, or it never will
  if [ "$status" = completed ]; then
    [ -z "$passed" ] || fail "$job passed, but $artifact isn't in the run: $url"
    passed=1
  fi
  again "$job ($status) hadn't uploaded $artifact after $minutes minutes: $url"
done
