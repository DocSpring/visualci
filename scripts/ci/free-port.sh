#!/usr/bin/env bash
# Makes sure nothing listens on the given TCP ports before a script binds them on 127.0.0.1 (FREE_PORT_ADDR), and says
# what did.
#
#   scripts/ci/free-port.sh <port>...
#
# For each port something holds, it prints the listener (ss) and, when it's a Docker container, which one. It stops
# only our own leftovers: on a CI runner (GITHUB_ACTIONS=true), a container labelled visualci-ci-run with another run
# whose GitHub Actions run has finished (one API call, with GH_TOKEN). A runner can keep an earlier job's containers,
# and Caddy's ports 80 and 443 can't move because the journeys' https://app.visualci.test URLs need them. Anything else (a process, an unlabelled
# container, one of a run still going, which may be another live job on a shared host) is never stopped: it waits up
# to FREE_PORT_WAIT seconds (default 60) for the port, then fails naming the holder.
#
# Containers label themselves: --label visualci-ci-run="$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT-$GITHUB_JOB".
set -uo pipefail

ci=${GITHUB_ACTIONS:-}
current="${GITHUB_RUN_ID:-local}-${GITHUB_RUN_ATTEMPT:-1}-${GITHUB_JOB:-job}"
wait_for=${FREE_PORT_WAIT:-60}
addr=${FREE_PORT_ADDR:-127.0.0.1} # the address the caller binds
sudo_=()
[ -n "$ci" ] && sudo -n true 2>/dev/null && sudo_=(sudo -n)
status=0

command -v ss >/dev/null || { echo "free-port.sh needs ss (iproute2)"; exit 1; }
# The listeners on a port that a bind to $addr would collide with: on $addr itself or on every address (0.0.0.0, *,
# [::]). One on another address doesn't count: GitHub's runners can have their egress proxy on 127.0.0.2:443 (5 and 6 Dec
# 2026, runs 47573706104 and 47654616118).
listeners() {
  ${sudo_[@]+"${sudo_[@]}"} ss -Hltnp "sport = :$1" 2>/dev/null | awk -v a="$addr" '{
    local = $4; sub(/:[0-9]+$/, "", local); gsub(/[][]/, "", local); sub(/%.*/, "", local)
    if (local == a || local == "0.0.0.0" || local == "*" || local == "::" || local == "::ffff:" a) print }'
}

# The containers holding a port: the one a listening process runs in (its cgroup names it), and any publishing it
holders() {
  local port=$1 pid id
  for pid in $(listeners "$port" | grep -oE 'pid=[0-9]+' | cut -d= -f2 | sort -u); do
    id=$(grep -oE '[0-9a-f]{64}' "/proc/$pid/cgroup" 2>/dev/null | head -1)
    [ -n "$id" ] && echo "$id"
  done
  docker ps -q --no-trunc --filter "publish=$port" 2>/dev/null
}

# Whether a container is a leftover we may stop: ours (labelled), from another run, and that run is over
leftover() {
  local id=$1 label run attempt
  [ -n "$ci" ] || return 1
  label=$(docker inspect -f '{{index .Config.Labels "visualci-ci-run"}}' "$id" 2>/dev/null)
  [ -n "$label" ] && [ "$label" != "$current" ] || return 1
  run=${label%%-*}
  # An earlier attempt of this same run: attempts run one after another, so it's over
  if [ "$run" = "${GITHUB_RUN_ID:-}" ]; then
    attempt=${label#*-}; attempt=${attempt%%-*}
    [ "$attempt" -lt "${GITHUB_RUN_ATTEMPT:-1}" ] 2>/dev/null && return 0
  fi
  [ -n "${GH_TOKEN:-}" ] && [ -n "${GITHUB_REPOSITORY:-}" ] || return 1
  [ "$(gh api "repos/$GITHUB_REPOSITORY/actions/runs/$run" -q .status 2>/dev/null)" = completed ]
}

for port in "$@"; do
  held=$(listeners "$port")
  [ -z "$held" ] && continue
  echo "port $port is taken:"
  echo "  ${held//$'\n'/$'\n'  }"
  for pid in $(grep -oE 'pid=[0-9]+' <<<"$held" | cut -d= -f2 | sort -u); do
    echo "  pid $pid: $(tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null)"
  done
  for id in $(holders "$port" | sort -u); do
    desc=$(docker ps -a --no-trunc --filter "id=$id" \
      --format '{{.Names}} ({{.Image}}, {{.Status}}, run {{.Label "visualci-ci-run"}})' 2>/dev/null)
    if leftover "$id"; then
      docker rm -f "$id" >/dev/null && echo "  removed container $desc: a leftover of a finished run"
    else
      echo "  container $desc: not ours to stop"
    fi
  done
  for ((i = 0; i < wait_for; i++)); do [ -z "$(listeners "$port")" ] && break; sleep 1; done
  if [ -n "$(listeners "$port")" ]; then
    echo "::error::port $port is still taken (above), and only a finished run's own containers are stopped: free it, or wait for the job that holds it"
    status=1
  else
    echo "  port $port is free now"
  fi
done
exit "$status"
