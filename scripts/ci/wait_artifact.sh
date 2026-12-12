#!/usr/bin/env bash
# Waits, in a CI job, for another job of the same run to upload an artifact: the app job's first part waits for the
# second part's coverage profiles (scripts/ci/coverage.sh). Exits 0 once the artifact is there. Exits 1 at once, with
# the other job's reason (its conclusion, its failed step and its URL), when that job ended without it (failed,
# cancelled, skipped) or isn't in the run at all; and when the wait runs out, which a job waiting for a runner can do.
#
#   scripts/ci/wait_artifact.sh <artifact> <the other job's name> [minutes, default 25]
#
# Needs GH_TOKEN with actions: read. Two requests a look, one look every WAIT_ARTIFACT_INTERVAL seconds (15): the run's
# token allows 1,000 requests an hour for the whole repository, and the other part usually ends first. Tests:
# scripts/ci/test_wait_artifact.py.
set -euo pipefail

artifact=${1:?the artifact to wait for}
job=${2:?the job that uploads it}
minutes=${3:-25}
interval=${WAIT_ARTIFACT_INTERVAL:-15}
run="repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID"

fail() {
  echo "::error title=No $artifact::$1"
  exit 1
}

deadline=$((SECONDS + minutes * 60))
passed=
while :; do
  if [ "$(gh api "$run/artifacts?name=$artifact" --jq '.total_count')" -gt 0 ]; then
    echo "$artifact is there after ${SECONDS}s"
    exit 0
  fi
  # The other job's latest attempt: status, conclusion, failed step and URL, split by the unit separator (a tab is
  # whitespace to read, which would drop an empty field); nothing when the job isn't in the run
  state=$(gh api "$run/attempts/$GITHUB_RUN_ATTEMPT/jobs?per_page=100" | jq -r --arg job "$job" '
    [.jobs[] | select(.name == $job)] | last // empty |
    [.status, (.conclusion // ""), ([.steps[]? | select(.conclusion == "failure") | .name] | first // ""), .html_url]
    | join("\u001f")')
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
  [ "$SECONDS" -lt "$deadline" ] || fail "$job ($status) hadn't uploaded $artifact after $minutes minutes: $url"
  sleep "$interval"
done
