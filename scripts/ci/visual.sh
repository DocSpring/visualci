#!/usr/bin/env bash
# VisualCI tests itself: seed a database, start the server against it, take screenshots of the landing page, the docs
# home and the app, and send them to VisualCI in one build with the Vitest component snapshots, the request tests' JSON
# snapshots and a few files the site serves to agents. CI runs it in the `visual` job (.github/workflows/ci.yml); it
# also runs on a dev machine with Postgres and S3 storage (MinIO or RustFS) up.
#
#   scripts/ci/visual.sh capture    seed, serve, take screenshots and component snapshots into tmp/visual
#   scripts/ci/visual.sh upload     send tmp/visual (and $VISUAL_JSON_DIR) to VisualCI as one build, and finalize it
#
# Needs: target/debug/visualci-server and visualci (cargo build), server/frontend/dist (pnpm build), and
# scripts/screenshots/node_modules with Playwright's Chromium. Settings: PORT (5151), DATABASE_URL (a database this
# script drops and recreates), S3_BUCKET, VISUAL_JSON_DIR (the request tests' JSON snapshots), VISUALCI_TOKEN.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
out=$root/tmp/visual
port=${PORT:-5151}
export DATABASE_URL=${DATABASE_URL:-postgres://loco:loco@127.0.0.1:55433/visualci_screenshots}
export S3_BUCKET=${S3_BUCKET:-visualci-screenshots}
export LOCO_ENV=development
# The month the seeded credit usage falls in (server/src/tasks/screenshots_seed.rs NOW).
export VISUALCI_NOW=2026-11-20T15:00:00Z
server=$root/target/debug/visualci-server
cli=$root/target/debug/visualci

capture() {
  rm -rf "$out"
  mkdir -p "$out"
  cd "$root/server"
  # A fresh database every time, so the seeded ids are the same.
  local db=${DATABASE_URL##*/}
  psql "${DATABASE_URL%/*}/postgres" -tAc "SELECT 1 FROM pg_database WHERE datname = '$db'" | grep -q 1 ||
    psql "${DATABASE_URL%/*}/postgres" -qc "CREATE DATABASE $db"
  "$server" db reset >"$out/seed.log" 2>&1 || { cat "$out/seed.log"; exit 1; }
  "$server" task screenshots:seed >>"$out/seed.log" 2>&1 || { cat "$out/seed.log"; exit 1; }
  PORT=$port "$server" start --binding 127.0.0.1 --no-banner >"$out/server.log" 2>&1 &
  server_pid=$!
  trap 'kill $server_pid 2>/dev/null || true' EXIT
  for _ in $(seq 1 60); do
    curl -fsS "http://127.0.0.1:$port/_ping" >/dev/null 2>&1 && break
    sleep 1
  done
  curl -fsS "http://127.0.0.1:$port/_ping" >/dev/null || { tail -50 "$out/server.log"; exit 1; }

  (cd "$root/scripts/screenshots" && node capture.mjs --base-url "http://127.0.0.1:$port" --out "$out/screenshots")
  (cd "$root/scripts/screenshots" && node checks.mjs --base-url "http://127.0.0.1:$port")

  # Files the site serves to agents.
  mkdir -p "$out/site/docs"
  curl -fsS "http://127.0.0.1:$port/llms.txt" -o "$out/site/llms.txt"
  curl -fsS "http://127.0.0.1:$port/docs/quick-start.md" -o "$out/site/docs/quick-start.md"
  if curl -fsS "http://127.0.0.1:$port/visualci.schema.json" -o "$out/site/visualci.schema.json" 2>/dev/null; then :; else
    rm -f "$out/site/visualci.schema.json"
  fi

  # Component snapshots, written fresh: the baselines are on VisualCI.
  cd "$root/server/frontend"
  find src -name __snapshots__ -type d -prune -exec rm -rf {} +
  npx vitest run -u
}

upload() {
  : "${VISUALCI_TOKEN:?VISUALCI_TOKEN is needed to upload}"
  local id
  id=$("$cli" build create)
  export VISUALCI_BUILD_ID=$id
  "$cli" upload "$out/screenshots" --prefix screenshots/ --platform chrome-linux
  "$cli" upload "$out/site" --prefix site/
  # `upload` skips .md files in a directory, so the docs page goes up by name.
  "$cli" snapshot site/docs/quick-start "$out/site/docs/quick-start.md" --format text
  "$cli" upload "$root/server/frontend/src" --from vitest --prefix components/
  if [ -n "${VISUAL_JSON_DIR:-}" ] && [ -d "$VISUAL_JSON_DIR" ]; then
    "$cli" upload "$VISUAL_JSON_DIR" --prefix json/ --format json
  fi
  "$cli" build finalize
}

case ${1:-} in
  capture) capture ;;
  upload) upload ;;
  *) sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
esac
