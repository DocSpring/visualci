#!/usr/bin/env bash
# Boots the app image CI just built, the way production runs it, before anything deploys it (the images job runs this,
# and deploy needs the images job). Tests run the app as a debug binary on the runner; only this runs the image's own
# entry point, user, files and production settings check. In production mode with every setting production requires
# (made-up values, a real-format GitHub App key), so a setting the image needs and the deploy lacks fails here, naming
# it, rather than in a crash-looping pod.
#
#   scripts/ci/image_smoke.sh <image>
#
# Against a throwaway Postgres and RustFS: `migrate`, then `serve`, checked on /up, /status and a page of the site;
# then one real build through the API with a project token (create, register a PNG, upload it, finalize), worked by
# the image's own `queue:work`, which must conclude it. Log in to ghcr.io first (the mirror's images).
set -Eeuo pipefail
image=${1:?usage: image_smoke.sh <image>}
root=$(cd "$(dirname "$0")/../.." && pwd)
postgres=ghcr.io/docspring/visualci/mirror/postgres:17@sha256:e711be2c7ff64c9eb8883fc87571621be6caa2f943d825a49e5d20ac5b0221d7
awscli=ghcr.io/docspring/visualci/mirror/aws-cli:2.17.0@sha256:7b7edf789765c22d75e61ad6f307c06950e15357b79ea1749104641ce3a11fec
run="${GITHUB_RUN_ID:-local}-${GITHUB_RUN_ATTEMPT:-1}-${GITHUB_JOB:-job}"
pg="smoke-pg-$run" app="smoke-app-$run"
work=$(mktemp -d)
fail() {
  echo "::error::image smoke: $*"
  if docker inspect "$app" >/dev/null 2>&1; then echo "--- app log"; docker logs "$app" 2>&1 | tail -60; fi
  exit 1
}
cleanup() {
  docker rm -f "$pg" "$app" "s3-$run" >/dev/null 2>&1 || true
  rm -rf "${work:?}"
}
trap cleanup EXIT
# A command that fails outside fail() (a pipeline, a $(…)) still says which.
trap 'echo "::error::image smoke: line $LINENO failed: $BASH_COMMAND"' ERR

"$root/scripts/ci/pull.sh" "$postgres" "$awscli"
docker rm -f "$pg" "$app" >/dev/null 2>&1 || true
docker run -d --rm --name "$pg" --label visualci-ci-run="$run" -p 127.0.0.1::5432 \
  -e POSTGRES_USER=visualci -e POSTGRES_PASSWORD=visualci -e POSTGRES_DB=visualci "$postgres" >/dev/null
pg_port=$(docker port "$pg" 5432/tcp | head -1 | sed 's/.*://')
# Over TCP: during the image's first start a temporary server answers on its socket, then restarts.
for _ in $(seq 1 30); do docker exec "$pg" pg_isready -q -h 127.0.0.1 -U visualci -d visualci && break; sleep 1; done
docker exec "$pg" pg_isready -q -h 127.0.0.1 -U visualci -d visualci || fail "Postgres didn't start"
psql() { docker exec -i "$pg" psql -qAt -v ON_ERROR_STOP=1 -U visualci -d visualci; }

# The blob store: RustFS from s3.sh under this run's name, and its bucket (production's exists; the app makes none).
s3=$(GITHUB_ENV='' "$root/scripts/ci/s3.sh" | tee /dev/stderr | sed -n 's/^RustFS (\(.*\)) on \(.*\)$/\2/p')
[ -n "$s3" ] || fail "RustFS didn't start"
bucket=visualci-smoke
keys=(-e AWS_ACCESS_KEY_ID=visualci -e AWS_SECRET_ACCESS_KEY=visualci-dev-secret -e AWS_DEFAULT_REGION=us-east-1)
# RustFS answers / a moment before its S3 calls work.
for _ in $(seq 1 10); do
  docker run --rm --network host "${keys[@]}" "$awscli" --endpoint-url "$s3" s3 mb "s3://$bucket" >/dev/null 2>&1 && break
  sleep 2
done
docker run --rm --network host "${keys[@]}" "$awscli" --endpoint-url "$s3" s3api head-bucket --bucket "$bucket" ||
  fail "couldn't make the bucket at $s3"

# A free port for the app: the kernel picks one for a throwaway listener, which is gone again before the app binds it.
port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
url="http://127.0.0.1:$port"
openssl genrsa 2048 2>/dev/null >"$work/github-app.pem"
# APP_KEY as key:generate writes it (32 bytes for AES-256), made here: every command in the image checks production's
# settings first, key:generate included.
key="base64:$(openssl rand -base64 32)"
# Every setting production requires; the image sets APP_ENV=production itself. Made-up values: nothing here reaches
# GitHub, Stripe or Postmark.
cat >"$work/env" <<ENV
APP_KEY=$key
APP_URL=$url
SERVER_HOST=127.0.0.1
SERVER_PORT=$port
DB_CONNECTION=pgsql
DATABASE_URL=postgres://visualci:visualci@127.0.0.1:$pg_port/visualci
CACHE_STORE=database
SESSION_DRIVER=database
QUEUE_CONNECTION=database
VISUALCI_S3_ENDPOINT=$s3
VISUALCI_S3_BUCKET=$bucket
VISUALCI_S3_ACCESS_KEY_ID=visualci
VISUALCI_S3_SECRET_ACCESS_KEY=visualci-dev-secret
VISUALCI_RENDERER_TOKEN=smoke-renderer-token
VISUALCI_WAITLIST=true
GITHUB_CLIENT_ID=Iv1.smoke
GITHUB_CLIENT_SECRET=smoke-github-client-secret
VISUALCI_GITHUB_APP_ID=1
VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64=$(base64 -w0 "$work/github-app.pem")
VISUALCI_GITHUB_WEBHOOK_SECRET=smoke-webhook-secret
VISUALCI_POSTMARK_SERVER_TOKEN=smoke-postmark-token
VISUALCI_STRIPE_SECRET_KEY=sk_live_smoke
VISUALCI_STRIPE_WEBHOOK_SECRET=whsec_smoke
ENV
# Every process as the pods run it: a read-only root, and storage/ an empty mount.
pod=(--network host --read-only --tmpfs "/app/storage:uid=10001,gid=10001" --env-file "$work/env")
in_image() { docker run --rm "${pod[@]}" "$image" "$@"; }
# On main the image was pushed, not loaded: pull it with retries, so a registry hiccup isn't reported as migrate failing.
docker image inspect "$image" >/dev/null 2>&1 || "$root/scripts/ci/pull.sh" "$image"

in_image migrate --force >"$work/migrate.log" 2>&1 || { tail -40 "$work/migrate.log"; fail "migrate failed"; }
docker run -d --name "$app" --label visualci-ci-run="$run" "${pod[@]}" "$image" >/dev/null
for _ in $(seq 1 60); do curl -fsS --max-time 5 -o /dev/null "$url/up" 2>/dev/null && break; sleep 1; done
curl -fsS --max-time 30 -o /dev/null "$url/up" || fail "serve didn't answer /up within 60 s"
status=$(curl -fsS --max-time 30 "$url/status") || fail "/status failed"
python3 -I -c 'import json, sys; json.loads(sys.argv[1])' "$status" || fail "/status isn't JSON: $status"
page=$(curl -fsS --max-time 30 "$url/") || fail "/ failed"
grep -qi '<html' <<<"$page" || fail "/ isn't a page (the image's public/ files)"
echo "serve: /up, /status and / answer"

# One real build, as a CI job sends it.
token="vci_smoke$(openssl rand -hex 16)"
hash=$(printf %s "$token" | sha256sum | cut -d' ' -f1)
psql <<SQL
INSERT INTO organizations (pid, slug, name, created_at, updated_at) VALUES (gen_random_uuid(), 'smoke', 'Smoke', now(), now());
INSERT INTO projects (pid, organization_id, slug, name, created_at, updated_at)
  SELECT gen_random_uuid(), id, 'web', 'web', now(), now() FROM organizations WHERE slug = 'smoke';
INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at)
  SELECT id, 'CI', '$hash', 'vci_sm', now(), now() FROM projects WHERE slug = 'web';
SQL
api() {
  local method=$1 path=$2 body=${3:-}
  curl -fsS --max-time 30 -X "$method" -H "authorization: Bearer $token" -H 'content-type: application/json' \
    ${body:+--data "$body"} "$url/api/v1$path"
}
json() { python3 -I -c 'import json, sys; v = json.load(sys.stdin)
for k in sys.argv[1].split("."): v = v[int(k)] if k.isdigit() else v[k]
print(v)' "$1"; }
"$root/scripts/ci/smoke.sh" image "$work/smoke.png"
size=$(stat -c %s "$work/smoke.png")
sha=$(sha256sum "$work/smoke.png" | cut -d' ' -f1)
build=$(api POST /builds '{"commit":"smoke","branch":"main"}') || fail "creating a build failed"
pid=$(json id <<<"$build")
snapshots=$(api POST "/builds/$pid/snapshots" \
  "{\"snapshots\":[{\"name\":\"smoke.png\",\"kind\":\"image\",\"sha256\":\"$sha\",\"size\":$size,\"content_type\":\"image/png\"}]}") ||
  fail "registering a snapshot failed"
upload=$(json snapshots.0.upload_url <<<"$snapshots")
curl -fsS --max-time 30 -X PUT -H 'content-type: image/png' --data-binary "@$work/smoke.png" -o /dev/null "$upload" ||
  fail "uploading to the signed URL failed"
api POST "/builds/$pid/finalize" >/dev/null || fail "finalizing the build failed"
# ProcessBuild is queued a few seconds out (finalizes close together run once), so the worker runs until the build
# concludes, as production's do: each pass works what's due and stops when nothing is.
state=
for _ in $(seq 1 40); do
  in_image queue:work --stop-when-empty --queue=sign-in,default,bundles >>"$work/worker.log" 2>&1 ||
    { tail -40 "$work/worker.log"; fail "queue:work failed"; }
  state=$(api GET "/builds/$pid" | json state) || fail "reading the build failed"
  [ "$state" = processing ] || break
  sleep 3
done
[ "$state" = completed ] || { tail -40 "$work/worker.log"; fail "the build is $state after its runs, not completed"; }
echo "image smoke passed: migrate, serve, and one build sent, worked and completed"
