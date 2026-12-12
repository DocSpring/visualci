#!/usr/bin/env bash
# Waits, in a CI job, for another job of the same run to upload an artifact: the app job's first part waits for the
# second part's coverage profiles (scripts/ci/coverage.sh). Exits 0 once the artifact is there, 1 when the other job
# ended without it (failed or cancelled) or when the wait ran out.
#
#   scripts/ci/wait_artifact.sh <artifact> <the other job's name> [minutes, default 25]
#
# Needs GH_TOKEN with actions: read. One request every 15 seconds for the artifact, and one every minute for the other
# job's state: the run's token allows 1,000 requests an hour for the whole repository.
set -euo pipefail

artifact=${1:?the artifact to wait for}
job=${2:?the job that uploads it}
minutes=${3:-25}
run="repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID"

deadline=$((SECONDS + minutes * 60))
tries=0
while [ "$SECONDS" -lt "$deadline" ]; do
  if [ "$(gh api "$run/artifacts?name=$artifact" --jq '.total_count')" -gt 0 ]; then
    echo "$artifact is there after ${SECONDS}s"
    exit 0
  fi
  tries=$((tries + 1))
  if [ $((tries % 4)) -eq 0 ]; then
    # The other job's latest attempt: ended without uploading it means it never will
    state=$(gh api "$run/attempts/$GITHUB_RUN_ATTEMPT/jobs?per_page=100" \
      --jq "[.jobs[] | select(.name == \"$job\")] | last | .status + \" \" + (.conclusion // \"\")")
    case $state in
      "completed success") ;; # uploaded just now: the next look finds it
      completed*)
        echo "::error title=No $artifact::$job ended ($state) without uploading $artifact"
        exit 1
        ;;
    esac
  fi
  sleep 15
done
echo "::error title=No $artifact::$job hadn't uploaded $artifact after $minutes minutes"
exit 1
