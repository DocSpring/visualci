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
#   - running but not answering: wait (Postgres recovering after a crash can take minutes), then `docker restart`;
#   - gone: `docker run` again with the image, command, data volume and credentials recorded the last time it answered.
#     Postgres is only run again on its own volume: if that's gone too, this stops rather than start an empty database.
# The record (~/.config/visualci-test-services/<name>.env, mode 600) is written only from a container that answers, and
# its volume never changes once set. Credentials are read from the container and go back through an env file: never
# printed, never on a command line. One run at a time per host (flock), so parallel runs never restart each other's.
set -euo pipefail
state_dir=${VISUALCI_TEST_SERVICES_STATE:-$HOME/.config/visualci-test-services}
say() { echo "test services: $*" >&2; }

# name|host port|container port|credential variables|data path|volume required|health check
services=(
  "visualci-postgres|55433|5432|POSTGRES_USER POSTGRES_PASSWORD POSTGRES_DB|/var/lib/postgresql/data|yes|pg_isready -q -h 127.0.0.1 -p 55433"
  "visualci-minio|59000|9000|MINIO_ROOT_USER MINIO_ROOT_PASSWORD|/data|no|curl -fsS -o /dev/null --max-time 5 http://127.0.0.1:59000/minio/health/live"
)

mkdir -p "$state_dir"
chmod 700 "$state_dir"
exec 9>"$state_dir/.lock"
flock -w 600 9 || {
  say "another check has held $state_dir/.lock for 10 minutes"
  exit 1
}

healthy() { bash -c "$1" >/dev/null 2>&1; }

wait_healthy() {
  local check=$1 seconds=$2
  for _ in $(seq 1 "$seconds"); do healthy "$check" && return 0; sleep 1; done
  return 1
}

# Values of the credential variables, as NAME=value lines (none when the container has none of them).
credentials() { docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$1" | grep -E "^($(tr ' ' '|' <<<"$2"))=" || true; }

# Records what it takes to run an answering container again. Refuses to change the recorded volume, and records
# nothing from a container missing a credential variable (one someone ran by hand without them).
record() {
  local name=$1 vars=$2 data=$3 file=$state_dir/$1.env
  local volume creds v
  volume=$(docker inspect -f "{{range .Mounts}}{{if eq .Destination \"$data\"}}{{.Name}}{{end}}{{end}}" "$name")
  creds=$(credentials "$name" "$vars")
  for v in $vars; do
    grep -q "^$v=" <<<"$creds" || {
      say "$name has no $v: keeping the earlier record"
      return 0
    }
  done
  local old_volume
  old_volume=$(sed -n 's/^VOLUME=//p' "$file" 2>/dev/null || true)
  if [ -n "$old_volume" ] && [ "$old_volume" != "$volume" ]; then
    say "$name now keeps $data in ${volume:-no volume}, not the recorded $old_volume: keeping the record (delete $file to accept the new one)"
    return 0
  fi
  local tmp
  tmp=$(mktemp "$state_dir/.$name.XXXXXX")
  chmod 600 "$tmp"
  {
    echo "IMAGE=$(docker inspect -f '{{.Config.Image}}' "$name")"
    echo "VOLUME=$volume"
    docker inspect -f '{{range .Config.Cmd}}CMD={{.}}{{"\n"}}{{end}}' "$name" | grep -v '^$' || true
    echo "$creds"
  } >"$tmp"
  mv "$tmp" "$file"
}

recreate() {
  local name=$1 port=$2 cport=$3 vars=$4 data=$5 need_volume=$6 file=$state_dir/$1.env
  if [ ! -f "$file" ]; then
    say "$name is gone and there's no record of how it ran ($file): set it up again as docs/test-services.md says"
    return 1
  fi
  local image volume cmd=() v
  image=$(sed -n 's/^IMAGE=//p' "$file")
  volume=$(sed -n 's/^VOLUME=//p' "$file")
  mapfile -t cmd < <(sed -n 's/^CMD=//p' "$file")
  if [ "$need_volume" = yes ]; then
    if [ -z "$volume" ] || ! docker volume inspect "$volume" >/dev/null 2>&1; then
      say "$name is gone and so is its data volume (${volume:-none recorded}): not starting an empty one in its place; see docs/test-services.md"
      return 1
    fi
  fi
  for v in $vars; do
    grep -q "^$v=" "$file" || {
      say "$name is gone and its record has no $v: see docs/test-services.md"
      return 1
    }
  done
  local args=(-d --name "$name" --restart unless-stopped -p "127.0.0.1:$port:$cport")
  [ -z "$volume" ] || args+=(-v "$volume:$data")
  say "$name is gone: running it again from $image${volume:+ on its data volume}"
  # The credentials go in through an env file (plain NAME=value lines), so they never appear in a command line.
  local env_file status=0
  env_file=$(mktemp "$state_dir/.$name.env.XXXXXX")
  chmod 600 "$env_file"
  grep -E "^($(tr ' ' '|' <<<"$vars"))=" "$file" >"$env_file"
  docker run "${args[@]}" --env-file "$env_file" "$image" "${cmd[@]}" >/dev/null || status=$?
  rm -f "$env_file"
  return "$status"
}

# app/src/testing.rs's default test database URL signs in as visualci/visualci, a test-only login that isn't the
# container's superuser. Created when missing, every time Postgres answers, so a container run again (or set up again
# from scratch) still has it. psql runs inside the container over its socket, as the container's own superuser.
test_role() {
  docker exec -i "$1" sh -c 'psql -q -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "${POSTGRES_DB:-$POSTGRES_USER}"' >/dev/null <<'SQL' ||
DO $$ BEGIN
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'visualci') THEN
    CREATE ROLE visualci LOGIN CREATEDB PASSWORD 'visualci';
  END IF;
END $$;
SQL
    say "couldn't create the visualci role in $1: tests using app/src/testing.rs's default database URL will fail to sign in"
}

# The container's last log lines, without any that could carry a credential (MinIO's banner names its root user).
last_logs() { docker logs --tail 20 "$1" 2>&1 | grep -viE 'pass|secret|root ?user|access ?key|credential' | sed 's/^/  /' >&2 || true; }

failed=
for entry in "${services[@]}"; do
  IFS='|' read -r name port cport vars data need_volume check <<<"$entry"
  if docker inspect "$name" >/dev/null 2>&1; then
    if healthy "$check"; then
      record "$name" "$vars" "$data"
      [ "$name" != visualci-postgres ] || test_role "$name"
      continue
    fi
    if [ "$(docker inspect -f '{{.State.Running}}' "$name")" = true ]; then
      # It may be starting (Postgres replays its log after a crash): give it time before restarting it.
      say "$name is running but not answering on 127.0.0.1:$port: waiting up to 3 minutes before restarting it"
      if ! wait_healthy "$check" 180; then
        say "$name still isn't answering: restarting it"
        docker restart "$name" >/dev/null
      fi
    else
      say "$name is stopped ($(docker inspect -f '{{.State.Status}}, exited {{.State.FinishedAt}}' "$name")): starting it"
      docker start "$name" >/dev/null
    fi
  else
    recreate "$name" "$port" "$cport" "$vars" "$data" "$need_volume" || {
      failed=1
      continue
    }
  fi
  if wait_healthy "$check" 180; then
    say "$name answers on 127.0.0.1:$port"
    record "$name" "$vars" "$data"
    [ "$name" != visualci-postgres ] || test_role "$name"
  else
    say "$name still doesn't answer on 127.0.0.1:$port after 3 minutes; its last log lines:"
    last_logs "$name"
    failed=1
  fi
done
[ -z "$failed" ] || {
  say "the test Postgres or blob store isn't up on $(hostname): the tests that need it would fail"
  exit 1
}
