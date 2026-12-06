#!/usr/bin/env bash
# The week's flaky CI jobs, from GitHub Actions (the weekly Flake digest workflow runs this): jobs that failed and then
# passed when someone re-ran them, in any workflow, on any branch. VisualCI's suites don't retry a test inside a run
# (cargo test, the journeys, the clients' tests), so a flake shows up as a re-run, and every re-run that passed counts.
# It fails when a job passed only on a re-run in more runs than the budget, so the failed workflow reaches whoever
# watches main's CI; otherwise it only prints the digest. Fix the test, or the cause of its flakes: don't raise the
# budget. Ported from rack-gateway's flake digest (sc-9611).
#
#   GH_TOKEN=... scripts/ci/flake_digest.sh [<days, default 7>]
set -euo pipefail

repo=${GITHUB_REPOSITORY:-DocSpring/visualci}
days=${1:-7}
budget=2 # the most runs a job may pass only on a re-run in, per week

since=$(date -u -v-"${days}"d +%F 2>/dev/null || date -u -d "${days} days ago" +%F)
# The budget counts runs from the day it started, so it started green. The week before it had 38 runs that passed only
# on a re-run (visual 14, mostly after app or visual-capture failed; journeys 7; app 6; clients 6), nearly all of them
# fixed by then. Once that day is more than a week ago, this line does nothing.
started=2026-12-07
[[ $since > $started ]] || since=$started
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

out() { printf '%s\n' "$*" | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"; }

# Runs that ended green after more than one attempt: "<run id>\t<attempts>\t<workflow>\t<branch>\t<url>". One day at a
# time: a filtered run list stops at 1,000 runs without saying so, and the repository has some 2,000 green runs a week.
: >"$work/reruns.tsv"
today=$(date -u +%F)
day=$since
while [[ ! $day > $today ]]; do
  total=$(gh api "repos/$repo/actions/runs?status=success&created=$day&per_page=1" --jq .total_count)
  if [ "$total" -gt 1000 ]; then
    out "${GITHUB_ACTIONS:+::warning::}$day had $total green runs: only the newest 1,000 are counted."
  fi
  gh api --paginate "repos/$repo/actions/runs?status=success&created=$day&per_page=100" \
    --jq '.workflow_runs[] | select(.run_attempt > 1)
      | [.id, .run_attempt, .name, (.head_branch // "-"), .html_url] | @tsv' >>"$work/reruns.tsv"
  day=$(date -u -d "$day + 1 day" +%F 2>/dev/null || date -u -j -v+1d -f %F "$day" +%F)
done

# One line per job that failed in an earlier attempt of a run that ended green: "<run>\t<workflow / job>\t<branch>\t<url>".
: >"$work/flaky.tsv"
while IFS=$'\t' read -r run attempts workflow branch url; do
  for ((attempt = 1; attempt < attempts; attempt++)); do
    gh api --paginate "repos/$repo/actions/runs/$run/attempts/$attempt/jobs?per_page=100" \
      --jq '.jobs[] | select(.conclusion == "failure" or .conclusion == "timed_out") | .name' |
      while IFS= read -r job; do
        [ -n "$job" ] && printf '%s\t%s / %s\t%s\t%s\n' "$run" "$workflow" "$job" "$branch" "$url"
      done >>"$work/flaky.tsv"
  done
done <"$work/reruns.tsv"

out "## Jobs that passed only when re-run, since $since"
out ""
out "$(wc -l <"$work/reruns.tsv" | tr -d ' ') runs needed more than one attempt. A job may pass only on a re-run in $budget runs a week."
out ""
# "<runs>\t<job>\t<branches>", most runs first: one row per job, a run counted once however many attempts failed.
summary=$(sort -u -t$'\t' -k1,2 "$work/flaky.tsv" | awk -F'\t' '
  { runs[$2]++; if (index(" " branches[$2] " ", " " $3 " ") == 0) branches[$2] = branches[$2] (branches[$2] ? " " : "") $3 }
  END { for (j in runs) printf "%d\t%s\t%s\n", runs[j], j, branches[j] }' | sort -t$'\t' -k1,1nr -k2,2)
if [ -z "$summary" ]; then
  out "None."
else
  while IFS=$'\t' read -r count job branches; do
    out "- $count run(s): \`$job\` ($branches)"
  done <<<"$summary"
  out ""
  out "The runs:"
  sort -u -t$'\t' -k1,2 "$work/flaky.tsv" | while IFS=$'\t' read -r _ job branch url; do
    out "- \`$job\` on $branch: $url"
  done
fi

over=$(awk -F'\t' -v budget="$budget" '$1 > budget' <<<"$summary")
if [ -n "$over" ]; then
  out ""
  out "Over the budget: fix these jobs' flaky tests, or the cause of their flakes."
  exit 1
fi
