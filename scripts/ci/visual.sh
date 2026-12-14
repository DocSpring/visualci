#!/usr/bin/env bash
# VisualCI tests itself: seed a database, start the app (app/, the Laravel Rust app production runs) against it, take
# screenshots of the landing page, the docs home and the app, and send them to VisualCI in one build with the Vitest
# component snapshots, the request tests' JSON snapshots and a few files the site serves to agents. CI runs it in the
# `visual-capture`, `visual-gallery` and `visual` jobs (ci.yml); it also runs on a build box with Postgres and S3 storage (RustFS) up.
#
#   scripts/ci/visual.sh capture    seed, serve and take the site's and the app's screenshots into tmp/visual
#   scripts/ci/visual.sh gallery    the gallery library's shots and checks, and the component snapshots (no server)
#   scripts/ci/visual.sh upload     send tmp/visual (and $VISUAL_JSON_DIR) to VisualCI as one build, and finalize it
#
# capture needs target/debug/visualci-app and target/debug/visualci (cargo build, after `pnpm build:local` in frontend
# so the CLI has its screens), frontend/dist (pnpm build in frontend) and scripts/screenshots/node_modules with Playwright's Chromium. gallery needs clients/gallery's packages
# (pnpm install && pnpm build there), GALLERY_PYTHON (a Python with clients/gallery/python and its examples'
# requirements installed, after its bin/assets), Hugo, frontend's packages and Playwright's Chromium and WebKit.
# Settings: PORT (5151), DATABASE_URL (a database this script drops and recreates), VISUALCI_S3_ENDPOINT and
# VISUALCI_S3_BUCKET (made if missing), VISUAL_JSON_DIR (the request tests' JSON snapshots), VISUALCI_TOKEN, and
# CAPTURE_ONLY to take only the shots whose names contain it, or any of its comma-separated parts (`scripts/on-dev capture <part>` runs it on a build box:
# no checks or site files, and the report's shots only for a `local-` part), and CAPTURE_SCALE for one of
# CI's two capture jobs: 1 takes every 1x shot, report-shots.mjs's and the site files, 2 the app's 2x shots and
# checks.mjs's checks (about 6 minutes in one job, on the CI's critical path; sc-11988). Unset, it does both.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
out=$root/tmp/visual
run=$root/tmp/visual-app
port=${PORT:-5151}
export DATABASE_URL=${DATABASE_URL:-postgres://loco:loco@127.0.0.1:55433/visualci_screenshots}
s3=${VISUALCI_S3_ENDPOINT:-http://127.0.0.1:59000}
bucket=${VISUALCI_S3_BUCKET:-visualci-screenshots}
app=${VISUALCI_APP_BIN:-$root/target/debug/visualci-app}
cli=$root/target/debug/visualci

# The bucket, as production's R2 bucket exists (the app makes none): the AWS CLI where it's installed (GitHub's
# runners), else its image.
make_bucket() {
  local keys=(-e AWS_ACCESS_KEY_ID=visualci -e AWS_SECRET_ACCESS_KEY=visualci-dev-secret -e AWS_DEFAULT_REGION=us-east-1)
  for _ in $(seq 1 10); do
    if command -v aws >/dev/null; then
      if AWS_ACCESS_KEY_ID=visualci AWS_SECRET_ACCESS_KEY=visualci-dev-secret AWS_DEFAULT_REGION=us-east-1 \
        aws --endpoint-url "$s3" s3api head-bucket --bucket "$bucket" >/dev/null 2>&1 ||
        AWS_ACCESS_KEY_ID=visualci AWS_SECRET_ACCESS_KEY=visualci-dev-secret AWS_DEFAULT_REGION=us-east-1 \
          aws --endpoint-url "$s3" s3 mb "s3://$bucket" >/dev/null 2>&1; then
        return 0
      fi
    elif docker run --rm --network host "${keys[@]}" amazon/aws-cli:2.17.0 --endpoint-url "$s3" \
      s3api head-bucket --bucket "$bucket" >/dev/null 2>&1 ||
      docker run --rm --network host "${keys[@]}" amazon/aws-cli:2.17.0 --endpoint-url "$s3" \
        s3 mb "s3://$bucket" >/dev/null 2>&1; then
      return 0
    fi
    sleep 2
  done
  echo "couldn't make the bucket $bucket at $s3" >&2
  exit 1
}

# psql where it's installed (GitHub's runners, docspring-dev), else Postgres's image: a build box has Docker only
sql() {
  if command -v psql >/dev/null; then psql "$@"; else docker run --rm --network host postgres:17 psql "$@"; fi
}

capture() {
  # A new state folder with no gallery title fails here, in seconds, not after the capture and the upload. Not with
  # CAPTURE_ONLY: a one-page capture is often a new page taken to look at before it has its title.
  local scale=${CAPTURE_SCALE-}
  case $scale in '' | 1 | 2) ;; *) echo "CAPTURE_SCALE=$scale: 1, 2 or unset" >&2; exit 2 ;; esac
  [ -n "${CAPTURE_ONLY-}" ] || [ "$scale" = 2 ] || VISUALCI_CLI=$cli "$root/scripts/ci/gallery_titles.sh"
  rm -rf "$out" "$run"
  mkdir -p "$out" "$run/storage/app" "$run/storage/framework" "$run/storage/logs"
  # The app serves the built React app and the site from its public folder.
  ln -sfn "$root/frontend/dist" "$run/public"
  "$root/scripts/ci/free-port.sh" "$port" || { echo "port $port is taken (above)" >&2; exit 1; }
  # A fresh database every time, so the seeded ids are the same.
  local db=${DATABASE_URL##*/}
  sql "${DATABASE_URL%/*}/postgres" -qc "DROP DATABASE IF EXISTS $db WITH (FORCE)"
  sql "${DATABASE_URL%/*}/postgres" -qc "CREATE DATABASE $db"
  make_bucket
  cat >"$run/env" <<EOF
APP_ENV=local
APP_DEBUG=false
APP_URL=http://127.0.0.1:$port
APP_BASE_PATH=$run
SERVER_HOST=127.0.0.1
SERVER_PORT=$port
LOG_CHANNEL=stderr
DB_CONNECTION=pgsql
DATABASE_URL=$DATABASE_URL
CACHE_STORE=database
SESSION_DRIVER=database
QUEUE_CONNECTION=database
VISUALCI_S3_ENDPOINT=$s3
VISUALCI_S3_PUBLIC_ENDPOINT=$s3
VISUALCI_S3_BUCKET=$bucket
VISUALCI_S3_ACCESS_KEY_ID=visualci
VISUALCI_S3_SECRET_ACCESS_KEY=visualci-dev-secret
VISUALCI_RENDERER_TOKEN=visual-renderer-token
VISUALCI_RENDERER_VERSION=$(cat "$root/docker/renderer.version")
VISUALCI_DEV_LOGIN=true
VISUALCI_NOW=2026-11-20T15:00:00Z
# Billing as on the hosted service, with payments on: a made-up key that nothing uses, since no shot clicks a payment
# button and no seeded organization has automatic reloads
VISUALCI_STRIPE_SECRET_KEY=screenshots-no-payments
EOF
  set -a
  . "$run/env"
  set +a
  echo "APP_KEY=$("$app" key:generate --show 2>/dev/null | tail -1)" >>"$run/env"
  set -a
  . "$run/env"
  set +a
  "$app" migrate --force >"$out/seed.log" 2>&1 || { cat "$out/seed.log"; exit 1; }
  "$app" screenshots:seed >>"$out/seed.log" 2>&1 || { cat "$out/seed.log"; exit 1; }
  # The webhook addresses the server builds name production's API (as the app's printed ones do: scripts/screenshots/public-hosts.mjs).
  # Only the server reads it here: the CLI and the renderers this script starts read the same variable,
  # and must go on talking to this server. Outside production it changes nothing else (app/src/http/hosts.rs).
  (cd "$run" && VISUALCI_API_URL=https://api.visualci.com exec "$app" serve >"$out/server.log" 2>&1) &
  server_pid=$!
  (cd "$run" && exec "$app" queue:work --queue=sign-in,default,bundles >"$out/worker.log" 2>&1) &
  worker_pid=$!
  trap 'kill $server_pid $worker_pid 2>/dev/null || true' EXIT
  for _ in $(seq 1 60); do
    curl -fsS "http://127.0.0.1:$port/up" >/dev/null 2>&1 && break
    sleep 1
  done
  curl -fsS "http://127.0.0.1:$port/up" >/dev/null || { tail -50 "$out/server.log"; exit 1; }
  # `visualci report`'s page, opened from the file the CLI writes: it needs no server, so it runs beside capture.mjs
  # (it took 1.9 minutes after it, on the CI's critical path; sc-11988). Its log is printed once it's done.
  # In a process group of its own, so a failed capture stops it with the `visualci review` servers it started (killed
  # on its own, node exits without stopping them, and they'd outlive the run on a build box)
  # Not local: the EXIT trap reads it after this function has returned
  report_pid=
  # The 1x shots' text, capture.mjs's and report-shots.mjs's, for the unshot-strings check below (every page has a 1x
  # shot)
  local text=
  if [ "$scale" != 2 ] && [ -z "${CAPTURE_ONLY:-}" ]; then text=$out/shot-text; rm -rf "$text"; fi
  local report=1
  [ "$scale" != 2 ] || report=
  case ${CAPTURE_ONLY-} in '' | local-*) ;; *) report= ;; esac
  if [ -n "$report" ]; then
    (cd "$root/scripts/screenshots" && exec setsid node report-shots.mjs --cli "$cli" --out "$out/screenshots" ${text:+--text "$text"}) >"$out/report-shots.log" 2>&1 &
    report_pid=$!
    trap 'kill $server_pid $worker_pid 2>/dev/null; kill -- "-$report_pid" 2>/dev/null || true' EXIT
  fi
  # One capture a shot: settling took 88 s for 894 shots on #832 and none settled late (images are awaited already)
  (cd "$root/scripts/screenshots" && VISUALCI_SETTLE=off node capture.mjs --base-url "http://127.0.0.1:$port" --out "$out/screenshots" ${CAPTURE_ONLY:+--only "$CAPTURE_ONLY"} ${scale:+--scale "$scale"} ${text:+--text "$text"})
  [ "$scale" = 1 ] || [ -n "${CAPTURE_ONLY-}" ] || (cd "$root/scripts/screenshots" && node checks.mjs --base-url "http://127.0.0.1:$port")
  # The 2x job's part ends here: the report's shots, the site files and the cards are the 1x job's
  [ "$scale" != 2 ] || return 0
  # One part's shots: only the report's, when the part named them
  if [ -n "${CAPTURE_ONLY-}" ] && [ -z "$report_pid" ]; then return 0; fi
  local report_status=0
  wait "$report_pid" || report_status=$?
  cat "$out/report-shots.log"
  [ "$report_status" -eq 0 ] || { echo "report-shots.mjs failed (exit $report_status)" >&2; exit 1; }
  # UI text no screenshot shows (unshot.mjs), once both scripts have saved theirs: listed in unshot.txt, which CI's
  # visual job fails on once the shots are on VisualCI, so the author can see what's there before adding the missing
  # state's shot
  rm -f "$out/unshot.txt"
  if [ -n "$text" ]; then
    (cd "$root/scripts/screenshots" && node unshot.mjs --text "$text") >"$out/unshot.txt" || true
    [ -s "$out/unshot.txt" ] && echo "unshot.mjs: $(wc -l <"$out/unshot.txt") string(s) no screenshot shows (tmp/visual/unshot.txt)" >&2
  fi
  # Files the site serves to agents.
  mkdir -p "$out/site/docs"
  curl -fsS "http://127.0.0.1:$port/llms.txt" -o "$out/site/llms.txt"
  curl -fsS "http://127.0.0.1:$port/docs/quick-start.md" -o "$out/site/docs/quick-start.md"
  if curl -fsS "http://127.0.0.1:$port/visualci.schema.json" -o "$out/site/visualci.schema.json" 2>/dev/null; then :; else
    rm -f "$out/site/visualci.schema.json"
  fi
  # The link-preview cards the prerender drew (scripts/og.mjs), so a broken card template shows up in review.
  rm -rf "$out/og" && cp -R "$root/frontend/dist/og" "$out/og"
}

# What needs no app server, beside capture in a job of its own (CI's visual-gallery): the gallery library's shots, its
# touch checks and framework sites, and the component snapshots. It writes under tmp/visual/screenshots/gallery*, apart
# from capture's shots, and frontend/src's __snapshots__.
gallery() {
  # Its own output only, cleared first: capture's shots beside it are left alone
  rm -rf "$out/screenshots/gallery" "$out/screenshots/gallery-frameworks"
  # The gallery library's own (clients/gallery, built by the CI job): no server needed.
  (cd "$root/scripts/screenshots" && node gallery.mjs --out "$out/screenshots")
  # Its full-size view in Chromium and WebKit: icons centred to the pixel, quick taps never zooming the page, no empty
  # frame between pictures on a slow network, and the swipe with real touch events.
  (cd "$root/scripts/screenshots" && node gallery-touch.mjs)
  # Its framework integrations' example sites, built and checked in the browser (GALLERY_PYTHON has MkDocs).
  (cd "$root/scripts/screenshots" && node gallery-frameworks.mjs --out "$out/screenshots")
  # Component snapshots, written fresh: the baselines are on VisualCI.
  cd "$root/frontend"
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
  "$cli" upload "$out/og" --prefix og/
  # `upload` skips .md files in a directory, so the docs page goes up by name.
  "$cli" snapshot site/docs/quick-start "$out/site/docs/quick-start.md" --format text
  "$cli" upload "$root/frontend/src" --from vitest --prefix components/
  if [ -n "${VISUAL_JSON_DIR:-}" ] && [ -d "$VISUAL_JSON_DIR" ]; then
    "$cli" upload "$VISUAL_JSON_DIR" --prefix json/ --format json
  fi
  "$cli" build finalize
}

case ${1:-} in
  capture) capture ;;
  gallery) gallery ;;
  upload) upload ;;
  *) sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
esac
