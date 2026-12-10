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
#
# Postgres runs with max_locks_per_transaction=256 (the default 64 ran out with every test dropping ~70 tables at once:
# "out of shared memory", 7 Dec 2026); a container running with less is run again on its own volume. Once an hour, the
# databases VisualCI's runs leave behind are dropped, up to 100 at a time, when nobody is connected: test copies
# (visualci_app_…_<n>, which a test run makes again) and previews' (visualci_preview_…) whose containers are gone, once
# their newest file is over 6 hours old; and every other test database (visualci_app_test and visualci_app_test_…: a
# story's base, the contention tests' _contention) once it's over 3 days old, since a run makes its bases again. Other
# projects' databases, and VisualCI's development ones, are never touched.
#
# Laravel's test pool makes only the numbered copies (visualci_app_test_1, …), but tests that boot a production app
# (app/tests/hosts.rs) connect to the base database itself: visualci_app_test, and every base a run names as its
# arguments (scripts/on-dev passes the ones its command's URL names, visualci_app_test_<story>), is made when missing.
# A base is dropped only once it's idle for 3 days. A name ending in _<number> is a copy's, which goes after 6 hours, so
# a story's base must not (visualci_app_test_sc123).
set -euo pipefail
state_dir=${VISUALCI_TEST_SERVICES_STATE:-$HOME/.config/visualci-test-services}
say() { echo "test services: $*" >&2; }
# Postgres's max_locks_per_transaction: enough for many tests dropping ~70 tables each at once.
LOCKS=256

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
  # Postgres always gets its lock table size, whatever the record says.
  [ "$name" != visualci-postgres ] || cmd=(postgres -c "max_locks_per_transaction=$LOCKS")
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

# SQL as the container's own superuser, over its socket.
superuser_sql() { docker exec -i "$1" sh -c 'psql -qAt -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "${POSTGRES_DB:-$POSTGRES_USER}"'; }

# A Postgres running with a smaller lock table than LOCKS is run again with LOCKS, on the same volume (the record keeps
# it). Tests connected at that moment fail once; it happens once per container.
locks() {
  local have
  have=$(superuser_sql "$1" <<<'SHOW max_locks_per_transaction' 2>/dev/null || true)
  [[ $have =~ ^[0-9]+$ ]] && [ "$have" -lt "$LOCKS" ] || return 0
  # Only when it can come back exactly as it is: the record names the volume it runs on, with every credential.
  local file=$state_dir/$1.env volume recorded v
  volume=$(docker inspect -f "{{range .Mounts}}{{if eq .Destination \"$5\"}}{{.Name}}{{end}}{{end}}" "$1")
  recorded=$(sed -n 's/^VOLUME=//p' "$file" 2>/dev/null || true)
  if [ -z "$volume" ] || [ "$volume" != "$recorded" ]; then
    say "warning: $1 runs with max_locks_per_transaction=$have, but its record doesn't name its volume (${volume:-none}): not restarting it; see docs/test-services.md"
    return 0
  fi
  for v in $4; do
    grep -q "^$v=" "$file" || {
      say "warning: $1 runs with max_locks_per_transaction=$have, but its record has no $v: not restarting it"
      return 0
    }
  done
  say "$1 runs with max_locks_per_transaction=$have: running it again with $LOCKS on the same volume"
  # A clean shutdown (a checkpoint) first, so it comes back without replaying its log.
  docker stop -t 120 "$1" >/dev/null || true
  docker rm -f "$1" >/dev/null
  # name, port, container port, credential variables, data path, volume required; then the health check.
  recreate "$1" "$2" "$3" "$4" "$5" "$6" && wait_healthy "$7" 180 && say "$1 answers with max_locks_per_transaction=$LOCKS"
}

# Whether a database is one of VisualCI's leftovers this may drop, by its name alone: a test copy (visualci_app_…_<n>, as
# laravel's test pool numbers them) or the database of a preview none of whose containers exist (`$2`: the slugs of the
# previews with any container, running or stopped, as preview.sh makes them).
# Plain names only, so one can't be quoted out of its DROP. scripts/dev/test_test_services.py tests it.
ours() {
  # Spelt out: a range like a-z follows the locale, and matched é.
  [[ $1 =~ ^[abcdefghijklmnopqrstuvwxyz0123456789_]+$ ]] || return 1
  case $1 in
    visualci_app_?*) [[ $1 =~ ^visualci_app_.+_[0123456789]+$ ]] && return 0 ;;
    visualci_preview_?*)
      local slug
      for slug in $2; do [ "$slug" != "${1#visualci_preview_}" ] || return 1; done
      return 0
      ;;
  esac
  return 1
}

# Whether a database left idle for 3 days may be dropped, by its name alone: any test database, visualci_app_test or
# visualci_app_test_<anything> (a story's base, the contention tests' visualci_app_test_…_contention), never a
# development one. Plain names only. scripts/dev/test_test_services.py tests it.
idle() {
  [[ $1 =~ ^visualci_app_test(_[abcdefghijklmnopqrstuvwxyz0123456789_]+)?$ ]]
}

# Whether a name is a base test database this may make: visualci_app_test or visualci_app_test_<story>, never a name
# the cleanup would drop, and at most 63 bytes (Postgres cuts a longer name, which could then end in _<number>).
# scripts/dev/test_test_services.py tests it.
base() {
  [ "${#1}" -le 63 ] && [[ $1 =~ ^visualci_app_test(_[abcdefghijklmnopqrstuvwxyz0123456789_]+)?$ ]] && ! ours "$1" ""
}

# Makes the base test databases (see the top) that are missing, owned by the visualci role: `$1` is the container, the
# rest the bases a run names.
bases() {
  local name=$1 db
  shift
  for db in visualci_app_test "$@"; do
    if ! base "$db"; then
      say "not making $db: a base test database is visualci_app_test or visualci_app_test_<story>, not ending in _<number>"
      continue
    fi
    [ "$(superuser_sql "$name" <<<"SELECT 1 FROM pg_database WHERE datname = '$db'" 2>/dev/null)" != 1 ] || continue
    if superuser_sql "$name" <<<"CREATE DATABASE \"$db\" OWNER visualci" >/dev/null 2>&1; then
      say "made the base test database $db in $name"
    else
      say "couldn't make the base test database $db in $name: tests that boot a production app (tests/hosts.rs) will fail"
    fi
  done
}

# Drops the databases VisualCI's runs left behind (see the top), at most once an hour.
prune() {
  local stamp=$state_dir/.pruned db dropped=0
  [ -z "$(find "$stamp" -mmin -60 2>/dev/null)" ] || return 0
  touch "$stamp"
  local live
  # Every container of a preview counts: vci-preview-<name> and its -app, -worker, -renderer and -server.
  live=$(docker ps -a --format '{{.Names}}' | sed -n 's/^vci-preview-\(.*\)$/\1/p' |
    sed -E 's/-(app|worker|renderer|server)$//' | tr -c 'a-z0-9\n' _ | sort -u | paste -sd' ' -)
  local days
  while IFS='|' read -r db days; do
    ours "$db" "$live" || { [ "$days" -ge 3 ] && idle "$db"; } || continue
    # A few at a time: each DROP checkpoints, and other runs wait on this script's lock.
    [ "$dropped" -lt 100 ] || break
    # Without FORCE: one someone connected to since the list was made stays.
    superuser_sql "$1" <<<"DROP DATABASE IF EXISTS \"$db\"" >/dev/null 2>&1 && dropped=$((dropped + 1))
  done < <(superuser_sql "$1" <<'SQL' || say "couldn't list the leftover databases in $1: nothing dropped this hour"
-- Each database with the whole days since its newest file changed (a run writes to every database it uses)
SELECT d.datname || '|' || extract(day FROM now() - newest)::int FROM pg_database d
CROSS JOIN LATERAL (
  -- Missing files are skipped: a dropped table's or database's can go between the listing and the look.
  SELECT max((pg_stat_file('base/' || d.oid || '/' || f, true)).modification) AS newest
  FROM pg_ls_dir('base/' || d.oid, true, false) f
) files
WHERE (d.datname LIKE 'visualci\_app\_%' OR d.datname LIKE 'visualci\_preview\_%')
  AND NOT d.datistemplate
  AND NOT EXISTS (SELECT 1 FROM pg_stat_activity a WHERE a.datid = d.oid)
  AND newest < now() - interval '6 hours'
ORDER BY 1;
SQL
  )
  [ "$dropped" -eq 0 ] || say "dropped $dropped databases left behind by test runs and previews in $1"
}

# Every run says so while the cleanup isn't keeping up (or failed: the hourly pass prints why), or the locks are short.
# It runs only before test runs, so a heartbeat would fire on every night nobody tests; this checks the state instead.
health() {
  local count locks
  count=$(superuser_sql "$1" <<<"SELECT count(*) FROM pg_database WHERE datname LIKE 'visualci\_%'" 2>/dev/null) || {
    say "couldn't count the databases in $1"
    return 0
  }
  locks=$(superuser_sql "$1" <<<'SHOW max_locks_per_transaction' 2>/dev/null || echo '?')
  [ "$count" -le 300 ] || say "warning: $1 has $count VisualCI databases, more than 300: the hourly cleanup isn't keeping up; see scripts/dev/test-services.sh"
  [ "$locks" = "$LOCKS" ] || say "warning: $1 runs with max_locks_per_transaction=$locks, not $LOCKS: parallel test runs may fail with 'out of shared memory'"
}

# The test sources this file for its functions alone.
[ -z "${TEST_SERVICES_FUNCTIONS_ONLY:-}" ] || return 0

failed=
for entry in "${services[@]}"; do
  IFS='|' read -r name port cport vars data need_volume check <<<"$entry"
  if docker inspect "$name" >/dev/null 2>&1; then
    if healthy "$check"; then
      record "$name" "$vars" "$data"
      if [ "$name" = visualci-postgres ]; then
        locks "$name" "$port" "$cport" "$vars" "$data" "$need_volume" "$check" || failed=1
        test_role "$name"
        bases "$name" "$@"
        prune "$name"
        health "$name"
      fi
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
    [ "$name" != visualci-postgres ] || { test_role "$name" && bases "$name" "$@"; }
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
