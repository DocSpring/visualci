#!/usr/bin/env bash
# Makes sure nothing listens on the given TCP ports before a script binds them, and says what did.
#
#   scripts/ci/free-port.sh <port>...
#
# For each port something holds, it prints the listener (ss) and, when it's a Docker container, which one. On a CI
# runner (GITHUB_ACTIONS=true) it then stops the holder, a container (docker rm -f) or a process (kill), and waits for
# the port to free: a runner can keep an earlier job's containers, and Caddy's ports 80 and 443 can't move because the
# journeys' https://app.visualci.test URLs need them (5 Dec 2026, run 47573706104: "listen tcp :443: bind: address
# already in use"). Anywhere else it stops nothing and fails, naming the holder, so a person decides.
set -uo pipefail

ci=${GITHUB_ACTIONS:-}
sudo_=()
[ -n "$ci" ] && sudo -n true 2>/dev/null && sudo_=(sudo -n)
status=0

command -v ss >/dev/null || { echo "free-port.sh needs ss (iproute2)"; exit 1; }
listeners() { ${sudo_[@]+"${sudo_[@]}"} ss -Hltnp "sport = :$1" 2>/dev/null; }

# The container a process runs in (its cgroup names it), or the one docker-proxy publishes the port for
container_of() {
  local pid=$1 port=$2 id
  id=$(grep -oE '[0-9a-f]{64}' "/proc/$pid/cgroup" 2>/dev/null | head -1)
  if [ -z "$id" ] && grep -q docker-proxy "/proc/$pid/comm" 2>/dev/null; then
    id=$(docker ps -q --no-trunc --filter "publish=$port" 2>/dev/null | head -1)
  fi
  [ -n "$id" ] && docker ps -a --no-trunc --filter "id=$id" --format '{{.ID}} {{.Names}} ({{.Image}}, {{.Status}})' 2>/dev/null
}

for port in "$@"; do
  held=$(listeners "$port")
  [ -z "$held" ] && continue
  echo "port $port is taken:"
  echo "  ${held//$'\n'/$'\n'  }"
  pids=$(grep -oE 'pid=[0-9]+' <<<"$held" | cut -d= -f2 | sort -u)
  containers=
  for pid in $pids; do
    c=$(container_of "$pid" "$port")
    if [ -n "$c" ]; then
      echo "  pid $pid is Docker container $c"
      containers="$containers ${c%% *}"
    else
      echo "  pid $pid: $(tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null)"
    fi
  done
  # Without sudo ss shows no process: a container publishing the port is still found
  for c in $(docker ps -q --no-trunc --filter "publish=$port" 2>/dev/null); do
    case $containers in *"$c"*) continue ;; esac
    echo "  Docker container $(docker ps -a --no-trunc --filter "id=$c" --format '{{.ID}} {{.Names}} ({{.Image}}, {{.Status}})') publishes it"
    containers="$containers $c"
  done
  if [ -z "$ci" ]; then
    echo "  stop it, or run with another port, and try again"
    status=1
    continue
  fi
  [ -z "$pids$containers" ] && echo "  (no process shown: no sudo to see it)"
  for c in $containers; do docker rm -f "$c" >/dev/null && echo "  removed container ${c:0:12}"; done
  for pid in $pids; do
    kill -0 "$pid" 2>/dev/null || continue
    grep -q docker-proxy "/proc/$pid/comm" 2>/dev/null && continue
    ${sudo_[@]+"${sudo_[@]}"} kill "$pid" 2>/dev/null && echo "  stopped pid $pid"
  done
  for _ in $(seq 1 15); do [ -z "$(listeners "$port")" ] && break; sleep 1; done
  if [ -n "$(listeners "$port")" ]; then
    echo "::error::port $port is still taken after stopping its holder"
    status=1
  else
    echo "  port $port is free now"
  fi
done
exit "$status"
