#!/usr/bin/env bash
# The journeys: VisualCI as production runs it, clicked through in a browser. Four hosts on .test names behind Caddy
# with TLS (visualci.test is the built site, app./api./mcp.visualci.test the app), database sessions and cache, the
# real cookies, and a GitHub stub in place of github.com (scripts/journeys/github-stub.mjs; production refuses any
# GITHUB_URL but github.com). No development sign-in: people sign in through "GitHub".
#
#   scripts/journeys/run.sh
#
# Needs:
# - the five names resolving to 127.0.0.1 (/etc/hosts): visualci.test, app.visualci.test, api.visualci.test,
#   mcp.visualci.test, github.test;
# - DATABASE_URL (a Postgres it may drop and create the database of), and VISUALCI_S3_ENDPOINT (RustFS or MinIO, default
#   http://127.0.0.1:59000);
# - the app built (VISUALCI_APP_BIN, default target/debug/visualci-app);
# - the frontend built for these hosts: in frontend,
#   `VISUALCI_SITE_URL=https://visualci.test VISUALCI_APP_URL=https://app.visualci.test
#    VISUALCI_API_URL=https://api.visualci.test VISUALCI_MCP_URL=https://mcp.visualci.test pnpm build &&
#    node scripts/site.mjs` (dist for the app, dist-site for the site);
# - Docker (Caddy, on ports 80 and 443; scripts/ci/free-port.sh says what holds them, and on CI removes a finished
#   run's leftover Caddy) and
#   Playwright's Chromium (scripts/screenshots).
#
# Screenshots of every step go to tmp/journeys/screenshots, and the upload's manifest (with each failed journey as a
# failed snapshot) to tmp/journeys/manifest.jsonl; the logs, and a failed journey's last page (failed/), to tmp/journeys.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
out=$root/tmp/journeys
run=$root/tmp/journeys-run
port=${PORT:-5151}
stub_port=${GITHUB_STUB_PORT:-5198}
app=${VISUALCI_APP_BIN:-$root/target/debug/visualci-app}
s3=${VISUALCI_S3_ENDPOINT:-http://127.0.0.1:59000}
bucket=${VISUALCI_S3_BUCKET:-visualci-journeys}
: "${DATABASE_URL:?DATABASE_URL is needed: a Postgres the journeys may drop and create the database of}"

fail() {
  echo "journeys: $*" >&2
  exit 1
}

for name in visualci.test app.visualci.test api.visualci.test mcp.visualci.test github.test; do
  [ "$(getent hosts "$name" | awk '{print $1}' | head -1)" = 127.0.0.1 ] ||
    fail "$name doesn't resolve to 127.0.0.1: add '127.0.0.1 $name' to /etc/hosts"
done
[ -x "$app" ] || fail "no app at $app: build it (cargo build -p visualci-app) or set VISUALCI_APP_BIN"
site=$root/frontend/dist-site
grep -q 'content="https://app.visualci.test"' "$site/index.html" 2>/dev/null ||
  fail "$site isn't built for the .test hosts (see the header of this script)"
command -v docker >/dev/null || fail "Docker is needed for Caddy"

rm -rf "$out" "$run"
mkdir -p "$out/screenshots" "$run/storage/app" "$run/storage/framework" "$run/storage/logs"
ln -sfn "$root/frontend/dist" "$run/public"
# The views that replace a package's (the OAuth consent page), as the image has them at /app/resources
ln -sfn "$root/app/resources" "$run/resources"

# A fresh database every run
db=${DATABASE_URL##*/}
psql "${DATABASE_URL%/*}/postgres" -qc "DROP DATABASE IF EXISTS $db WITH (FORCE)"
psql "${DATABASE_URL%/*}/postgres" -qc "CREATE DATABASE $db"

# The bucket, through the AWS CLI or its image, as production's R2 bucket exists (the app makes none). Region
# us-east-1: with "auto", the CLI's CreateBucket names a location RustFS refuses, and the journeys ran with no bucket
# until the first-run journeys stored a file (8 Dec 2026). A bucket that can't be made fails the run here.
s3cmd=(aws)
command -v aws >/dev/null || s3cmd=(docker run --rm --network host -e AWS_ACCESS_KEY_ID -e AWS_SECRET_ACCESS_KEY -e AWS_DEFAULT_REGION amazon/aws-cli:2.17.0)
export AWS_ACCESS_KEY_ID=visualci AWS_SECRET_ACCESS_KEY=visualci-dev-secret AWS_DEFAULT_REGION=us-east-1
made=
for _ in $(seq 1 10); do
  if "${s3cmd[@]}" --endpoint-url "$s3" s3api head-bucket --bucket "$bucket" >/dev/null 2>&1 ||
    "${s3cmd[@]}" --endpoint-url "$s3" s3 mb "s3://$bucket" >/dev/null 2>&1; then
    made=1
    break
  fi
  sleep 2
done
[ -n "$made" ] || fail "couldn't make the bucket $bucket at $s3"
unset AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_DEFAULT_REGION

# Production's configuration (talira-ai/infra, k3s/resources/visualci/laravel/config.yaml) on the .test hosts. Only
# APP_ENV differs: testing, the one environment besides local that may point GITHUB_URL at the stub.
cat >"$run/env" <<EOF
APP_ENV=testing
APP_DEBUG=false
APP_URL=https://app.visualci.test
APP_BASE_PATH=$run
SERVER_HOST=127.0.0.1
SERVER_PORT=$port
LOG_CHANNEL=stderr
VISUALCI_SITE_URL=https://visualci.test
VISUALCI_APP_URL=https://app.visualci.test
VISUALCI_API_URL=https://api.visualci.test
VISUALCI_MCP_URL=https://mcp.visualci.test
VISUALCI_MCP_HOSTS=mcp.visualci.test,api.visualci.test
OAUTH_ISSUER=https://mcp.visualci.test
OAUTH_AUTHORIZATION_ENDPOINT=https://app.visualci.test/oauth/authorize
VISUALCI_TRUSTED_PROXIES=127.0.0.1/32
VISUALCI_WAITLIST=false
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
VISUALCI_RENDERER_TOKEN=journeys-renderer-token
VISUALCI_RENDERER_VERSION=$(cat "$root/docker/renderer.version")
GITHUB_URL=http://github.test:$stub_port
GITHUB_CLIENT_ID=journeys
GITHUB_CLIENT_SECRET=journeys-secret
VISUALCI_GITHUB_APP_ID=1
VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64=$(openssl genrsa -traditional 2048 2>/dev/null | base64 -w0)
VISUALCI_GITHUB_WEBHOOK_SECRET=journeys-webhook
EOF
set -a
. "$run/env"
set +a
echo "APP_KEY=$("$app" key:generate --show 2>/dev/null | tail -1)" >>"$run/env"
set -a
. "$run/env"
set +a

# Caddy's container, named and labelled for this run. free-port.sh then clears the ports this run binds on 127.0.0.1
# (80 and 443 can't move, since the hosts' https URLs need them), stopping only a finished run's leftover Caddy: never
# another live job's.
caddy="visualci-journeys-caddy-${GITHUB_RUN_ID:-local}-${GITHUB_RUN_ATTEMPT:-1}-${GITHUB_JOB:-journeys}"
docker rm -f "$caddy" >/dev/null 2>&1 || true
"$root/scripts/ci/free-port.sh" 80 443 "$port" "$stub_port" || fail "a port the journeys need is taken (above)"

pids=()
cleanup() {
  kill "${pids[@]}" 2>/dev/null || true
  docker rm -f "$caddy" >/dev/null 2>&1 || true
}
trap cleanup EXIT

"$app" migrate --force >"$out/migrate.log" 2>&1 || { cat "$out/migrate.log"; exit 1; }
# Claude Code's client, as if its metadata document (on claude.ai) had just been fetched: the consent page for a known
# app is shot from it, and the server fetches nothing from outside (stored within a day, the document isn't fetched)
claude=https://claude.ai/oauth/claude-code-client-metadata
psql "$DATABASE_URL" -qc "INSERT INTO oauth_clients (client_key, client_id, registration, name, redirect_uris,
    metadata_fetched_at, created_at)
  VALUES (encode(sha256('$claude'::bytea), 'hex'), '$claude', 'metadata_document', 'Claude Code',
    '[\"http://localhost/callback\",\"http://127.0.0.1/callback\"]',
    (extract(epoch FROM now()) * 1000000)::bigint, (extract(epoch FROM now()) * 1000000)::bigint)" \
  || fail "storing Claude Code's OAuth client"
(cd "$run" && exec "$app" serve >"$out/server.log" 2>&1) &
pids+=($!)
(cd "$run" && exec "$app" queue:work --queue=sign-in,default,bundles >"$out/worker.log" 2>&1) &
pids+=($!)
# The stub sends the App's webhooks straight to the app, signed with its secret
STUB_APP_URL="http://127.0.0.1:$port" STUB_WEBHOOK_SECRET=journeys-webhook \
  node "$root/scripts/journeys/github-stub.mjs" "$stub_port" >"$out/github-stub.log" 2>&1 &
pids+=($!)

# Caddy listens on 127.0.0.1 only, where /etc/hosts sends the .test names: GitHub's runners can have their egress proxy
# on 127.0.0.2:443, and a bind to every address fails on it (5 and 6 Dec 2026, runs 47573706104 and 47654616118).
cat >"$run/Caddyfile" <<EOF
{
	local_certs
	skip_install_trust
	default_bind 127.0.0.1
}
visualci.test {
	tls internal
	root * /site
	try_files {path} {path}/index.html {path}.html
	file_server
}
app.visualci.test, api.visualci.test, mcp.visualci.test {
	tls internal
	reverse_proxy 127.0.0.1:$port
}
EOF
docker run -d --name "$caddy" --network host \
  --label visualci-ci-run="${GITHUB_RUN_ID:-local}-${GITHUB_RUN_ATTEMPT:-1}-${GITHUB_JOB:-journeys}" \
  -v "$run/Caddyfile:/etc/caddy/Caddyfile:ro" -v "$site:/site:ro" "${CADDY_IMAGE:-caddy:2.11.9}" >/dev/null

for _ in $(seq 1 60); do
  curl -fsSk https://app.visualci.test/up >/dev/null 2>&1 && curl -fsSk https://visualci.test/ >/dev/null 2>&1 && break
  sleep 1
done
curl -fsSk https://app.visualci.test/up >/dev/null || { tail -50 "$out/server.log"; docker logs "$caddy" 2>&1 | tail -20; fail "the app isn't up behind Caddy"; }

status=0
# Each failed journey's entry for VisualCI (scripts/screenshots/journey-report.mjs), shared by both runs
: >"$out/failures.jsonl"
(cd "$root/scripts/screenshots" && node journeys.mjs --out "$out/screenshots") || status=$?

# Sign-ups closed, as production runs until launch: the app again with VISUALCI_WAITLIST=true
kill "${pids[0]}" 2>/dev/null || true
wait "${pids[0]}" 2>/dev/null || true
(cd "$run" && VISUALCI_WAITLIST=true exec "$app" serve >"$out/server-waitlist.log" 2>&1) &
pids[0]=$!
for _ in $(seq 1 60); do curl -fsSk https://app.visualci.test/up >/dev/null 2>&1 && break; sleep 1; done
(cd "$root/scripts/screenshots" && node journeys.mjs --out "$out/screenshots" --only waitlist) || status=$?
echo "== server errors"
grep -hE ' 5[0-9][0-9] |panicked' "$out/server.log" "$out/server-waitlist.log" | head -20 || true
# What CI uploads: every screenshot, and each failed journey as a failed snapshot, which fails the build
node "$root/scripts/screenshots/journey-report.mjs" --screenshots "$out/screenshots" --failures "$out/failures.jsonl" \
  --status "$status" >"$out/manifest.jsonl" || status=1
exit $status
