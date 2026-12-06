#!/usr/bin/env bash
# Makes sure the test database host's shared services answer before a command uses them, and brings them back when they
# don't: visualci-postgres (Postgres, 127.0.0.1:55433) and visualci-minio (MinIO, 127.0.0.1:59000) on docspring-dev.
# scripts/on-dev runs it there (over ssh, `bash -s`) before any `run` that uses that host's test database; run it by
# hand the same way: `ssh docspring-dev.hs bash -s < scripts/dev/test-services.sh`. docs/test-services.md has the
# setup.
#
# Their restart policy (unless-stopped) isn't enough: when the kernel's OOM killer takes containerd and Docker restarts,
# Docker can mark the containers as stopped by hand and then never starts them (6 Dec 2026, 07:07 UTC). So for each:
#   - answering: nothing to do;
#   - stopped: `docker start` (same container, same data);
#   - running but not answering: `docker restart`;
#   - gone: `docker run` again with the image, credentials and data volume recorded the last time it was seen.
# What's recorded (image, port, volume and the credential variables) is in /root/.config/visualci-test-services/, mode
# 600, written on every run that finds the container: credentials are read from the container, never printed.
set -euo pipefail
state_dir=${VISUALCI_TEST_SERVICES_STATE:-$HOME/.config/visualci-test-services}
say() { echo "test services: $*" >&2; }

# name port container-port credential-variables data-path health-command
services=(
  "visualci-postgres|55433|5432|POSTGRES_USER POSTGRES_PASSWORD POSTGRES_DB|/var/lib/postgresql/data|pg_isready -q -h 127.0.0.1 -p 55433"
  "visualci-minio|59000|9000|MINIO_ROOT_USER MINIO_ROOT_PASSWORD|/data|curl -fsS -o /dev/null --max-time 5 http://127.0.0.1:59000/minio/health/live"
)

healthy() { bash -c "$1" >/dev/null 2>&1; }

wait_healthy() {
  local check=$1
  for _ in $(seq 1 60); do healthy "$check" && return 0; sleep 1; done
  return 1
}

# Records what it takes to run the container again: its image, its data volume (if any) and its credential variables.
record() {
  local name=$1 vars=$2 data=$3 file=$state_dir/$1.env
  mkdir -p "$state_dir"
  chmod 700 "$state_dir"
  local tmp
  tmp=$(mktemp "$state_dir/.$name.XXXXXX")
  chmod 600 "$tmp"
  {
    echo "IMAGE=$(docker inspect -f '{{.Config.Image}}' "$name")"
    echo "VOLUME=$(docker inspect -f "{{range .Mounts}}{{if eq .Destination \"$data\"}}{{.Name}}{{end}}{{end}}" "$name")"
    echo "CMD=$(docker inspect -f '{{join .Config.Cmd " "}}' "$name")"
    docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$name" | grep -E "^($(tr ' ' '|' <<<"$vars"))="
  } >"$tmp"
  mv "$tmp" "$file"
}

recreate() {
  local name=$1 port=$2 cport=$3 vars=$4 data=$5 file=$state_dir/$1.env
  [ -f "$file" ] || {
    say "$name is gone and there's no record of how it ran ($file): set it up again as docs/test-services.md says"
    return 1
  }
  local image volume cmd
  image=$(sed -n 's/^IMAGE=//p' "$file")
  volume=$(sed -n 's/^VOLUME=//p' "$file")
  cmd=$(sed -n 's/^CMD=//p' "$file")
  local args=(-d --name "$name" --restart unless-stopped -p "127.0.0.1:$port:$cport")
  [ -n "$volume" ] && args+=(-v "$volume:$data")
  say "$name is gone: running it again from $image${volume:+ with its data volume}"
  # The credentials go in through an env file (read as plain NAME=value lines), so they never appear in a command line.
  local env_file status=0 cmd_args
  read -ra cmd_args <<<"$cmd"
  env_file=$(mktemp "$state_dir/.$name.env.XXXXXX")
  chmod 600 "$env_file"
  grep -E "^($(tr ' ' '|' <<<"$vars"))=" "$file" >"$env_file"
  docker run "${args[@]}" --env-file "$env_file" "$image" "${cmd_args[@]}" >/dev/null || status=$?
  rm -f "$env_file"
  return "$status"
}

failed=
for entry in "${services[@]}"; do
  IFS='|' read -r name port cport vars data check <<<"$entry"
  if docker inspect "$name" >/dev/null 2>&1; then
    record "$name" "$vars" "$data"
    healthy "$check" && continue
    if [ "$(docker inspect -f '{{.State.Running}}' "$name")" = true ]; then
      say "$name is running but not answering on 127.0.0.1:$port: restarting it"
      docker restart "$name" >/dev/null
    else
      say "$name is stopped ($(docker inspect -f '{{.State.Status}}, exited {{.State.FinishedAt}}' "$name")): starting it"
      docker start "$name" >/dev/null
    fi
  else
    recreate "$name" "$port" "$cport" "$vars" "$data" || { failed=1; continue; }
  fi
  if wait_healthy "$check"; then
    say "$name answers on 127.0.0.1:$port again"
  else
    say "$name still doesn't answer on 127.0.0.1:$port after 60 s; its last log lines:"
    docker logs --tail 20 "$name" 2>&1 | sed 's/^/  /' >&2
    failed=1
  fi
done
[ -z "$failed" ] || { say "the test Postgres or blob store isn't up on $(hostname): the tests that need it would fail"; exit 1; }
