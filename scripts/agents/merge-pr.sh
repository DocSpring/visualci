#!/usr/bin/env bash
# Merges a pull request of DocSpring/visualci the way agents must: holding the main-merge lock from the last rebase to
# the merge, with no polling of GitHub. Run it from the PR's checkout, in the background:
#
#   scripts/agents/merge-pr.sh <pr>             queue for the lock, rebase and push if main moved, then hold the lock
#   scripts/agents/merge-pr.sh <pr> --go        when the pushed commit's checks finish: check them and merge (or say
#                                               why not); prints the answer
#   scripts/agents/merge-pr.sh <pr> --release   give the lock up without merging
#
# While it holds the lock it subscribes the session that started it (its Fleetlayer address, found before it queues,
# with --target) to the branch's check_run and workflow_run events (Fleetlayer delivers them as messages; if it can't,
# it gives the lock back before pushing) and waits on a local fifo, making no GitHub calls. Run --go when the new commit's last
# check finishes: the "VisualCI" check_run or the CI workflow_run completing, whichever comes last (a --go while
# another check still runs only says it's still holding). After a review, wait for that VisualCI check_run event rather
# than sending --go straight away: GitHub takes a few seconds to half a minute to mark the check passed (--go looks
# again every 10 s for up to a minute before it calls a build still waiting for review). When it needed no rebase, CI has already run on the commit,
# so it makes --go's check itself straight away, and merges or exits (you're woken as it ends); it holds only while a
# check is still running. --go makes two GitHub calls (the commit's VisualCI checks, again while one looks unreviewed,
# and one gh pr view) and then:
#   - merges if the VisualCI checks passed and GitHub says CLEAN (squash; GitHub deletes the branch itself);
#   - releases if a check failed or a VisualCI build is waiting for review (review it, then run this again);
#   - keeps holding if a check is still running (run --go again when it finishes).
# Before pushing a rebase it compares the PR's own diff with what it was: if resolving onto main changed it, it stops
# and releases without pushing, so a person or agent looks first. It does the same when a Cargo.lock or pnpm-lock.yaml
# no longer matches its manifests after the rebase (checked when the PR touches a manifest or lockfile of that kind).
#
# It doesn't queue for the lock while the PR's head commit has a VisualCI build waiting for review: it stops with the
# build's address (exit 4) instead, after looking again for up to a minute in case a review just happened. Review it, then
# run this again. (6 Dec 2026: #354 held main-merge for its whole 90
# minutes while its build waited for a review nobody knew about.)
#
# Exit codes: 0 merged; 1 refused (red check, conflict, changed diff, stale lockfile, someone else pushed); 3 released
# by --release; 4 a VisualCI build waits for review; 5 held for MERGE_PR_HOLD minutes (default 80, counted from taking
# the lock: main-merge's lease lasts 90) with no merge.
set -uo pipefail

REPO=DocSpring/visualci
# This session's Fleetlayer address (`<tab>@<node>`), from `fleetlayer me --json`
session_address() {
  local a
  a=$(fleetlayer me --json 2>/dev/null | sed -n 's/^ *"address": *"\([^"]*\)".*/\1/p' | head -1)
  # Outside a session it still answers, with the caller "-" (`-@<node>`), which subscribe can't take as a target
  case $a in "" | -@*) return 1 ;; esac
  echo "$a"
}
pr=${1:?usage: merge-pr.sh <pr> [--go|--release]}
mode=${2:-}
dir=${XDG_RUNTIME_DIR:-/tmp}/visualci-merge-pr
fifo=$dir/$pr.fifo
pidfile=$dir/$pr.pid
mkdir -p "$dir"

# Whether a pid is a live run holding this PR (not a reused pid, an editor on this file or a --go client)
holding() { kill -0 "$1" 2>/dev/null && grep -qE "merge-pr\.sh $pr --held\$" <<<"$(ps -p "$1" -o command= 2>/dev/null)"; }

# The run holding the lock for this PR on this machine, if it's still alive: the pid in its pid file
holder() {
  local pid
  pid=$(cat "$pidfile" 2>/dev/null) && [ -n "$pid" ] && holding "$pid" && echo "$pid"
}

# The fifo's inode, to tell the fifo this run made from one a later run made in its place
inode() { stat -c %i "$1" 2>/dev/null || stat -f %i "$1" 2>/dev/null; }

# A second run for a PR already held (a retry while the lease service was away) refuses before it queues, rebases or
# touches the fifo: its exit used to delete the holder's fifo, leaving the live holder unreachable ("nothing holds the
# lock for #N here" while it held main-merge; 6 Dec 2026, ~30 minutes of lock lost).
refuse_if_held() {
  local pid
  pid=$(holder) || return 0
  echo "#$pr is already held here by run $pid: talk to it with --go or --release, or stop that run first"
  exit 1
}

# Claims the PR on this machine: creates the pid file only if there is none (noclobber, so two runs can't both win).
# A pid file and fifo left by a run that ended (crashed, killed, or its pid now another process) are removed, once.
claim() {
  local old
  for _ in 1 2; do
    if (set -C; echo $$ >"$pidfile") 2>/dev/null; then return 0; fi
    refuse_if_held
    old=$(cat "$pidfile" 2>/dev/null)
    echo "removing the leftover lock files of run ${old:-?}, which has ended"
    rm -f "$pidfile" "$fifo"
  done
  echo "couldn't claim #$pr here: another run keeps taking it"; exit 1
}

# A commit's VisualCI check runs, one per line: name, status, conclusion, title, build address. Only each check's newest
# run: a re-run leaves the older one on the commit, and its build waiting for review isn't this one's (sc-11138).
visualci_runs() {
  gh api "repos/$REPO/commits/$1/check-runs?per_page=100" -q '[.check_runs[]
    | select(.name | startswith("VisualCI"))] | group_by(.name) | map(max_by(.id)) | .[]
    | [.name, .status, (.conclusion // ""), (.output.title // ""), (.details_url // "")] | @tsv'
}

# The commit's VisualCI check runs, read again while one says it waits for review, for up to MERGE_PR_REVIEW_WAIT
# seconds (default 60) every MERGE_PR_RECHECK (default 10): GitHub's check lags a review by a few seconds to half a
# minute (sc-11138). An empty answer, a failed call, keeps the last one.
settled_runs() {
  local runs again waited=0 step=${MERGE_PR_RECHECK:-10}
  [[ $step =~ ^[0-9]+$ ]] || step=10
  runs=$(visualci_runs "$1")
  while unreviewed "$runs" >/dev/null && [ "$waited" -lt "${MERGE_PR_REVIEW_WAIT:-60}" ]; do
    sleep "$step"
    waited=$((waited + (step > 0 ? step : 1)))
    again=$(visualci_runs "$1")
    [ -n "$again" ] && runs=$again
  done
  printf '%s\n' "$runs"
}

# Says which of a commit's VisualCI builds wait for review, with their addresses; false when none does
unreviewed() {
  local waiting
  waiting=$(awk -F '\t' 'tolower($4) ~ /waiting for review/ {print "  " $1 ": " $4 " " $5}' <<<"$1")
  [ -n "$waiting" ] || return 1
  echo "$waiting"
}

case $mode in
  --go | --release)
    [ -p "$fifo" ] || { echo "nothing holds the lock for #$pr here"; exit 1; }
    reply=$(mktemp -u "$dir/$pr.reply.XXXXXX")
    mkfifo "$reply"
    trap 'rm -f "$reply"' EXIT
    # shellcheck disable=SC2016
    if ! timeout 10 bash -c 'echo "$1 $2" > "$3"' _ "${mode#--}" "$reply" "$fifo"; then
      echo "the holder isn't reading"; exit 1
    fi
    timeout 120 cat "$reply"
    exit 0
    ;;
  --held) ;;
  "")
    refuse_if_held
    # Don't queue for the lock while the PR's latest build waits for review: it would hold main-merge for nothing
    if waiting=$(unreviewed "$(settled_runs "$(git rev-parse HEAD)")"); then
      echo "#$pr's VisualCI build waits for review, so not queueing for the lock: review it, then run this again"
      echo "$waiting"
      exit 4
    fi
    # The session to tell about CI, resolved now (a run that waits long in line, through a Fleetlayer restart, may no
    # longer be recognised as its session's: 6 Dec 2026, #363 subscribed nobody and its CI results reached no one)
    MERGE_PR_TARGET=$(session_address) || { echo "can't tell which Fleetlayer session this is, so nobody would hear CI: run it from your agent's shell"; exit 1; }
    export MERGE_PR_TARGET
    exec fleetlayer lease run main-merge --payload "{\"repo\":\"$REPO\"}" --reason "merge PR #$pr" \
      --ttl 90m -- "$0" "$pr" --held
    ;;
  *) echo "unknown option $mode"; exit 1 ;;
esac

# --- Holding the lock from here, for at most MERGE_PR_HOLD (inside the lease's 90 minutes, or it ends under us)
claim
ino=
# On exit, remove the fifo and pid file only while they're still this run's: never another run's that replaced them
cleanup() {
  [ -n "$ino" ] && [ "$(inode "$fifo")" = "$ino" ] && rm -f "$fifo"
  [ "$(cat "$pidfile" 2>/dev/null)" = "$$" ] && rm -f "$pidfile"
  [ -n "${subscribed:-}" ] && fleetlayer unsubscribe ci --branch "$branch" --target "$target" >/dev/null 2>&1
}
trap cleanup EXIT
trap 'exit 143' TERM
hold=${MERGE_PR_HOLD:-80}
deadline=$(( $(date +%s) + hold * 60 ))
branch=$(git branch --show-current)
head_ref=$(gh pr view "$pr" --repo "$REPO" --json headRefName -q .headRefName)
[ "$branch" = "$head_ref" ] || { echo "this checkout is on '$branch', but #$pr is '$head_ref'"; exit 1; }
[ -z "$(git status --porcelain --untracked-files=no)" ] || { echo "the checkout has uncommitted changes"; exit 1; }

# The lockfiles that no longer match their manifests after the rebase. Git merges a lockfile line by line, so one that
# both the PR and main changed can rebase cleanly and still be stale; CI runs cargo with --locked and pnpm with
# --frozen-lockfile, so every job would fail on it (6 Dec 2026: #378, rebased onto #379, failed eight jobs that way).
# When the PR's diff touches any Cargo manifest or lockfile, every tracked Cargo.lock is checked (a path dependency
# reaches across them: loco's example uses the gallery crate), and the same for pnpm. Neither check installs anything.
# Only cargo's or pnpm's own "the lockfile needs updating" counts as stale: any other failure (no network for the
# registry, no toolchain here) is printed and skipped, and CI still runs.
stale_lockfiles() {
  local changed l d out stale=
  changed=$(git diff --name-only --no-renames origin/main HEAD)
  if grep -qE '(^|/)Cargo\.(toml|lock)$' <<<"$changed"; then
    while IFS= read -r l; do
      d=$(dirname "$l")
      if ! command -v cargo >/dev/null; then echo "no cargo here: not checking $l" >&2; continue; fi
      if ! out=$(cargo metadata --locked --format-version 1 --manifest-path "$d/Cargo.toml" 2>&1 >/dev/null); then
        if grep -q -- '--locked was passed' <<<"$out"; then stale="$stale $l"
        else echo "couldn't check $l (not counted as stale): $(tail -1 <<<"$out")" >&2; fi
      fi
    done < <(git ls-files '*Cargo.lock')
  fi
  if grep -qE '(^|/)(package\.json|pnpm-(lock|workspace)\.yaml)$' <<<"$changed"; then
    while IFS= read -r l; do
      d=$(dirname "$l")
      if ! command -v pnpm >/dev/null; then echo "no pnpm here: not checking $l" >&2; continue; fi
      if ! out=$(cd "$d" && pnpm install --lockfile-only --frozen-lockfile 2>&1); then
        if grep -q ERR_PNPM_OUTDATED_LOCKFILE <<<"$out"; then stale="$stale $l"
        else echo "couldn't check $l (not counted as stale): $(grep -m1 ERR_PNPM <<<"$out" || tail -1 <<<"$out")" >&2; fi
      fi
    done < <(git ls-files '*pnpm-lock.yaml')
  fi
  echo "${stale# }"
}

# Rebase with commit signing when the checkout doesn't configure it (the agents' key)
git_() { git "$@"; }
key=$HOME/.ssh/agent_signing_ed25519.pub
if [ -z "$(git config user.signingkey)" ] && [ -f "$key" ]; then
  git_() { git -c gpg.format=ssh -c user.signingkey="$key" -c commit.gpgsign=true "$@"; }
fi

# Subscribe before pushing anything: a run nobody hears about would hold the lock until it runs out
target=${MERGE_PR_TARGET:-$(session_address)}
if ! fleetlayer subscribe ci --branch "$branch" --kind github.check_run,github.workflow_run --target "${target:-?}" >/dev/null; then
  echo "couldn't subscribe ${target:-this session} to $branch's CI results, so nobody would hear when to run --go:"
  echo "  giving the lock back without pushing; run this again from your agent's shell"
  exit 1
fi
subscribed=1

git fetch -q origin main "$branch"
[ "$(git rev-parse HEAD)" = "$(git rev-parse "origin/$branch")" ] || { echo "HEAD isn't what's on $branch"; exit 1; }
if git merge-base --is-ancestor origin/main HEAD; then
  echo "up to date with main"
  pushed=
else
  before=$(git diff -U0 "$(git merge-base origin/main HEAD)" HEAD | git patch-id --stable | cut -d' ' -f1)
  old=$(git rev-parse HEAD)
  if ! git_ rebase -q origin/main; then
    git rebase --abort
    echo "rebase onto main conflicts: rebase by hand, push, and run this again"
    exit 1
  fi
  after=$(git diff -U0 origin/main HEAD | git patch-id --stable | cut -d' ' -f1)
  if [ "$before" != "$after" ]; then
    git reset -q --hard "$old"
    echo "rebasing onto main changed the PR's own diff: rebase by hand, check it, push, and run this again"
    exit 1
  fi
  stale=$(stale_lockfiles)
  if [ -n "$stale" ]; then
    git reset -q --hard "$old"
    echo "after rebasing onto main, $stale no longer matches its manifests (CI's --locked and --frozen-lockfile would"
    echo "  fail on it): rebase by hand, regenerate it (cargo metadata, pnpm install --lockfile-only), push, and run this again"
    exit 1
  fi
  git push -q --force-with-lease="$branch:$old" origin "HEAD:$branch" || { echo "push refused"; exit 1; }
  echo "rebased onto main and pushed"
  pushed=1
fi
sha=$(git rev-parse HEAD)

rm -f "$fifo"; mkfifo "$fifo"
ino=$(inode "$fifo")
exec 3<>"$fifo"
if [ -n "$pushed" ]; then
  echo "holding the lock for $sha: when CI completes, run: $0 $pr --go"
  echo "  (if it reports a build waiting for review, review it, then run $0 $pr again to requeue)"
else
  echo "holding the lock for $sha, which needed no rebase"
fi

# Answers --go: prints one line and sets $verdict to an exit code when the lock should go
check() {
  verdict=
  local runs mstate
  # Right after a review, GitHub can still show the check waiting: settled_runs looks again for up to a minute, well
  # under --go's 120 s wait.
  runs=$(settled_runs "$sha")
  if [ -z "$runs" ]; then echo "no VisualCI check on $sha yet: still holding"; return; fi
  if grep -qE $'\tcompleted\t(failure|cancelled|timed_out|action_required)\t' <<<"$runs"; then
    echo "a VisualCI check failed on $sha, so not merging:"
    echo "  ${runs//$'\n'/$'\n'  }"; verdict=1; return
  fi
  if waiting=$(unreviewed "$runs"); then
    echo "a VisualCI build waits for review, so giving the lock back: review it, then run $0 $pr again to requeue:"
    echo "$waiting"; verdict=4; return
  fi
  if grep -qvE $'\tcompleted\t' <<<"$runs"; then echo "a VisualCI check is still running: still holding"; return; fi
  # shellcheck disable=SC2016
  # One call: the merge state (RED when any check failed) and the head commit
  read -r mstate head < <(gh pr view "$pr" --repo "$REPO" --json mergeStateStatus,headRefOid,statusCheckRollup -q '
    ([.statusCheckRollup[] | (.conclusion // .state)]
      | any(. == "FAILURE" or . == "ERROR" or . == "CANCELLED" or . == "TIMED_OUT")) as $red
    | "\(if $red then "RED" else .mergeStateStatus end) \(.headRefOid)"')
  if [ "$head" != "$sha" ]; then echo "someone pushed $head to the branch: not merging"; verdict=1; return; fi
  case $mstate in
    CLEAN)
      if gh pr merge "$pr" --repo "$REPO" --squash --match-head-commit "$sha"; then echo "merged #$pr"; verdict=0
      else echo "gh pr merge failed"; verdict=1; fi ;;
    RED) echo "a check failed on $sha: not merging"; verdict=1 ;;
    BEHIND | DIRTY) echo "GitHub says $mstate: main moved without the lock; run this again"; verdict=1 ;;
    *) echo "GitHub says $mstate (a check still running?): still holding" ;;
  esac
}

# With no rebase, CI has already run on the commit and no new check_run will come: check it now
if [ -z "$pushed" ]; then
  check
  [ -n "$verdict" ] && exit "$verdict"
  echo "when CI completes, run: $0 $pr --go"
  echo "  (if it reports a build waiting for review, review it, then run $0 $pr again to requeue)"
fi

while :; do
  left=$(( deadline - $(date +%s) ))
  if [ "$left" -le 0 ]; then echo "held for $hold minutes without a merge: releasing"; exit 5; fi
  # At most 5 s per read: bash can miss a TERM that arrives just as read starts waiting, and then ran its trap only
  # when the read timed out, up to MERGE_PR_HOLD later (4 of 600 in a probe; test_merge_pr's SIGTERM test, 12 Dec 2026)
  read -r -t $(( left < 5 ? left : 5 )) -u 3 cmd reply || continue
  case $cmd in
    go)
      out=$(check 2>&1; echo "__done=$verdict")
      code=${out##*__done=}
      out=${out%__done=*}; out=${out%$'\n'} ;;
    release) out="released"; code=3 ;;
    *) continue ;;
  esac
  echo "$out"
  # shellcheck disable=SC2016
  timeout 30 bash -c 'printf "%s\n" "$1" > "$2"' _ "$out" "$reply" || true
  [ -n "${code:-}" ] && exit "$code"
done
