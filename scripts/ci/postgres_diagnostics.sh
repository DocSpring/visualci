#!/usr/bin/env bash
# What CI's app job records about its Postgres service and its runner, so a failure at the database explains itself.
#
#   scripts/ci/postgres_diagnostics.sh start <container>     before the tests: log every connection and every statement
#                                                            slower than a second, and print the runner's load and CPU
#                                                            steal
#   scripts/ci/postgres_diagnostics.sh failure <container>   after a failed run: what each connection is doing
#
# The container's log, with the lines these settings add, is printed when the job stops the service container.
# (6 Dec 2026, run 47632207805: three tests timed out connecting at boot, and Postgres's log said nothing about them.
# These lines say whether their connections arrived, and how busy the runner was.)
set -euo pipefail
mode=${1:?usage: postgres_diagnostics.sh start|failure <container>}
container=${2:?usage: postgres_diagnostics.sh start|failure <container id>}
psql() { docker exec "$container" psql -U visualci -d postgres -X -v ON_ERROR_STOP=1 "$@"; }

case $mode in
  start)
    psql -qc "ALTER SYSTEM SET log_connections = on" \
      -c "ALTER SYSTEM SET log_disconnections = on" \
      -c "ALTER SYSTEM SET log_min_duration_statement = 1000" \
      -c "ALTER SYSTEM SET log_lock_waits = on" \
      -c "ALTER SYSTEM SET fsync = off" \
      -c "ALTER SYSTEM SET full_page_writes = off" \
      -c "ALTER SYSTEM SET synchronous_commit = off" \
      -c "SELECT pg_reload_conf()" >/dev/null
    echo "Postgres now logs connections, disconnections, lock waits and statements over 1 s"
    echo "Runner: $(nproc) CPUs, load average $(cut -d' ' -f1-3 /proc/loadavg)"
    # vmstat's last column is CPU steal (st): time the hypervisor gave this VM's CPUs to another
    vmstat 1 3
    ;;
  failure)
    echo "Runner load average now: $(cut -d' ' -f1-3 /proc/loadavg)"
    psql -c "SELECT pid, datname, state, wait_event_type, wait_event, backend_start, xact_start, query_start,
                    left(query, 120) AS query
               FROM pg_stat_activity WHERE backend_type = 'client backend' ORDER BY backend_start" \
      -c "SELECT count(*) AS connections, current_setting('max_connections') AS max_connections
               FROM pg_stat_activity WHERE backend_type = 'client backend'"
    ;;
  *) echo "unknown mode $mode" >&2; exit 2 ;;
esac
