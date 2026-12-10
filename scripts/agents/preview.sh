#!/usr/bin/env bash
# A branch's preview on docspring-dev, for a person to click through before a visible change merges: the seeded app
# (`screenshots:seed`: orgs acme and side-project, user ada@example.com) on its own port, database and bucket, with a
# setup script that sends it builds, and a one-click sign-in page.
#
#   scripts/agents/preview.sh <name> <port> <setup script> [--no-build]
#
# From a worktree on your own machine: builds the app and CLI with scripts/on-dev, builds the frontend here, copies it
# to the on-dev checkout, then runs the rest there. Prints the sign-in link, http://docspring-dev.hs:<port>/preview.html?to=…,
# which signs in as ada and opens the page the setup chose. Run it again to start over (the database and bucket are
# made anew); stop it with `scripts/agents/preview.sh <name> stop`. Before the link it prints screenshots of the page it
# opens and of each page the setup names with `shoot` (390 and 1440 wide, light and dark, in
# $TMPDIR/visualci-preview-<name>/): read every one before you hand the link to anyone, and look again after each change.
#
# It comes back by itself after docspring-dev restarts or its OOM killer strikes (6 Dec 2026): the app, the worker and
# nginx are containers that Docker restarts when they exit (`--restart unless-stopped`); their healthchecks only report
# (`docker ps` says unhealthy), nothing restarts a hung one. Postgres and MinIO are docspring-dev's own containers.
#
# The setup script is sourced on docspring-dev with these at hand (scripts/agents/previews/ has examples):
#   project <org/slug>                   create a project (as ada) and use it for what follows
#   png <file> <r> <g> <b> [w h]         write a PNG of one colour
#   draw_py <args> <<PY                  run a Python drawing with blank, box and save_png (previews/canvas.py)
#   send <branch> <commit> <dir> [pr]    send a build of the images under <dir>; prints the build's number
#   approve <build number>               approve every change in a build (as ada, through the MCP server)
#   sql <statement>                      run SQL on the preview's database (for states the API can't make)
#   open_at <path>                       where the sign-in link sends you (default /)
#   shoot <path>                         screenshot this page too: every page the change touches
# and a scratch directory for its files as $1. Ports 5188-5193 are other previews'; pick another.
set -euo pipefail

host=${ON_DEV_HOST:-docspring-dev.hs}
name=${1:?name}
port=${2:?port}

if [ "${PREVIEW_ON_DEV:-}" != 1 ]; then
  root=$(git rev-parse --show-toplevel)
  checkout=/opt/code/visualci/checkouts/$(basename "$root")
  if [ "$port" = stop ]; then
    exec ssh "$host" "cd $checkout && PREVIEW_ON_DEV=1 bash scripts/agents/preview.sh $name stop"
  fi
  setup=${3:?setup script}
  if [ "${4:-}" != --no-build ]; then
    (cd "$root" && ON_DEV_HOST=$host scripts/on-dev build -p visualci-app -p visualci-cli)
  fi
  # Quiet, but a failing build's output is shown (tsc writes its errors to stdout).
  build_log=$(mktemp)
  (cd "$root/frontend" && pnpm build >"$build_log" 2>&1) || { tail -30 "$build_log"; exit 1; }
  rsync -a --delete "$root/frontend/dist/" "$host:$checkout/frontend/dist/"
  rsync -a "$root/scripts/agents/" "$host:$checkout/scripts/agents/"
  # The link at the end is what says it worked; a failure there is this script's.
  out=$(ssh "$host" "cd $checkout && PREVIEW_ON_DEV=1 bash scripts/agents/preview.sh $name $port $setup")
  printf '%s\n' "$out" | sed '$d' | { grep -v '^shoot: ' || true; }
  link=$(printf '%s\n' "$out" | tail -1)
  mapfile -t pages < <(printf '%s\n' "$out" | sed -n 's/^shoot: //p')
  # Look before anyone else does: the page the link opens and the setup's `shoot` pages, at both widths in both themes
  # (preview-shots.mjs). Read every one; the link comes last.
  shots=${TMPDIR:-/tmp}/visualci-preview-$name
  rm -rf "$shots"
  (cd "$root/scripts/screenshots" && [ -d node_modules ] || pnpm install --frozen-lockfile >/dev/null 2>&1) || true
  if (cd "$root/scripts/screenshots" && node preview-shots.mjs "$link" "$shots" ${pages[@]+"${pages[@]}"} >/dev/null); then
    echo "Look at these before you hand over the link:"
    ls "$shots"/*.png
  else
    echo "preview.sh: the preview's screenshots failed (above): open the link yourself and look first" >&2
  fi
  echo "$link"
  exit 0
fi

# On docspring-dev, in the on-dev checkout.
root=$(pwd)
run=/opt/code/visualci/previews/$name
slug=$(printf %s "$name" | tr -c 'a-z0-9\n' _)
db=visualci_preview_$slug
bucket=visualci-preview-$(printf %s "$name" | tr -c 'a-z0-9\n' -)
base=postgres://loco:loco@127.0.0.1:55433
s3=http://127.0.0.1:59000

stop() {
  for pid in "$run"/*.pid; do
    [ -f "$pid" ] && kill "$(cat "$pid")" 2>/dev/null || true
    rm -f "$pid"
  done
  # `-server`: the app's container as an earlier version of this script named it.
  docker rm -f "vci-preview-$name" "vci-preview-$name-app" "vci-preview-$name-server" "vci-preview-$name-worker" \
    >/dev/null 2>&1 || true
}
if [ "$port" = stop ]; then
  stop
  echo "stopped $name"
  exit 0
fi
case $port in 518[89] | 519[0-3]) echo "port $port belongs to another preview" >&2; exit 1 ;; esac
# Past `stop`: with port `stop`, `$((port + 20000))` reads a variable named stop, which `set -u` refuses.
url=http://127.0.0.1:$port
# The app listens here, behind nginx on $port: nginx sends the bucket's paths to MinIO (which listens on localhost
# only, and only some ports reach docspring-dev from outside), so the browser loads images through the preview's port.
app_port=$((port + 20000))
public=http://$(hostname -s).hs:$port
setup=$root/${3:?setup script}

stop
sleep 1
# docspring-dev's Postgres and MinIO: started if a restart left them down (each keeps its port mapping).
docker start visualci-postgres visualci-minio >/dev/null
for _ in $(seq 1 30); do psql "$base/postgres" -qtAc 'SELECT 1' >/dev/null 2>&1 && break; sleep 1; done
for _ in $(seq 1 30); do curl -fsS "$s3/minio/health/live" >/dev/null 2>&1 && break; sleep 1; done
mkdir -p "$run/storage/app" "$run/storage/framework" "$run/storage/logs"
rm -rf "$run/public" "$run/work" && cp -R "$root/frontend/dist" "$run/public" && mkdir -p "$run/work"
cp "$root/target/debug/visualci-app" "$run/visualci-app"
cp "$root/target/debug/visualci" "$run/visualci"
psql "$base/postgres" -qc "DROP DATABASE IF EXISTS $db WITH (FORCE)"
psql "$base/postgres" -qc "CREATE DATABASE $db"
aws() {
  docker run --rm --network host -e AWS_ACCESS_KEY_ID=visualci -e AWS_SECRET_ACCESS_KEY=visualci-dev-secret \
    -e AWS_DEFAULT_REGION=us-east-1 amazon/aws-cli:2.17.0 --endpoint-url "$s3" "$@"
}
aws s3 rb --force "s3://$bucket" >/dev/null 2>&1 || true
aws s3 mb "s3://$bucket" >/dev/null
cat >"$run/env" <<ENV
APP_ENV=local
APP_DEBUG=false
APP_URL=$public
OAUTH_ISSUER=http://localhost:$port
APP_BASE_PATH=$run
SERVER_HOST=127.0.0.1
SERVER_PORT=$app_port
LOG_CHANNEL=stderr
DB_CONNECTION=pgsql
DATABASE_URL=$base/$db
CACHE_STORE=database
SESSION_DRIVER=database
QUEUE_CONNECTION=database
VISUALCI_S3_ENDPOINT=$s3
VISUALCI_S3_PUBLIC_ENDPOINT=$public
VISUALCI_S3_BUCKET=$bucket
VISUALCI_S3_ACCESS_KEY_ID=visualci
VISUALCI_S3_SECRET_ACCESS_KEY=visualci-dev-secret
VISUALCI_RENDERER_TOKEN=preview-renderer-token
VISUALCI_RENDERER_VERSION=$(cat "$root/docker/renderer.version")
VISUALCI_DEV_LOGIN=true
ENV
set -a; . "$run/env"; set +a
echo "APP_KEY=$("$run/visualci-app" key:generate --show 2>/dev/null | tail -1)" >>"$run/env"
set -a; . "$run/env"; set +a
cd "$run"
./visualci-app migrate --force >"$run/seed.log" 2>&1
./visualci-app screenshots:seed >>"$run/seed.log" 2>&1
# The app serves public/ as it was when it started, so the sign-in page goes in first; ?to= says where it goes after.
cat >"$run/public/preview.html" <<'HTML'
<!doctype html>
<meta charset="utf-8">
<title>Signing in…</title>
<p>Signing in as ada@example.com…</p>
<script src="/preview.js"></script>
HTML
# In its own file: the app's Content-Security-Policy refuses inline scripts.
cat >"$run/public/preview.js" <<'JS'
const to = new URLSearchParams(location.search).get("to") || "/";
fetch("/auth/dev-login", { method: "POST", headers: { "content-type": "application/json" },
  body: JSON.stringify({ email: "ada@example.com" }) })
  .then((r) => { if (!r.ok) throw new Error(`sign-in: ${r.status}`); location.href = to.startsWith("/") ? to : "/"; })
  .catch((e) => { document.body.textContent = String(e); });
JS
# Host passes through unchanged: MinIO checks it against the signed URL, which names the public address.
# Browsers send Sec-Fetch-Site only over https or localhost, and the app's CSRF check falls back to a token the frontend
# doesn't send, so on http://docspring-dev.hs every save failed with 419 (8 Dec 2026). nginx says same-origin when a
# request's Origin is the preview's own address, as a browser would over https; another site's request still gets 419.
cat >"$run/nginx.conf" <<NGINX
map \$http_upgrade \$connection_upgrade { default upgrade; '' close; }
map "\$http_sec_fetch_site|\$http_origin|\$http_host" \$preview_fetch_site {
  default "";
  "~^([^|]+)\|" \$1;
  "~^\|http://([^|]+)\|\1\$" same-origin;
}
server {
  listen $port;
  client_max_body_size 0;
  proxy_http_version 1.1;
  proxy_set_header Host \$http_host;
  proxy_buffering off;
  proxy_request_buffering off;
  proxy_read_timeout 1h;
  location /$bucket/ { proxy_pass $s3; }
  location / {
    proxy_pass http://127.0.0.1:$app_port;
    # Here, not with Host above: a location's own proxy_set_header lines replace the server's.
    proxy_set_header Sec-Fetch-Site \$preview_fetch_site;
    proxy_set_header Upgrade \$http_upgrade;
    proxy_set_header Connection \$connection_upgrade;
  }
}
NGINX
# Each restarts by itself; the app and worker run in Ubuntu 22.04, docspring-dev's own, so its build runs there.
restarting() {
  docker run -d --name "vci-preview-$name-$1" --network host --restart unless-stopped "${@:2}" >/dev/null
}
app() {
  local role=$1 command=$2
  restarting "$role" -v "$run:$run" -w "$run" -v /usr/share/zoneinfo:/usr/share/zoneinfo:ro "${@:3}" ubuntu:22.04 \
    bash -c "set -a; . ./env; set +a; exec ./visualci-app $command >>$role.log 2>&1"
}
app app serve --health-cmd "bash -c 'exec 3<>/dev/tcp/127.0.0.1/$app_port'" --health-interval 30s --health-retries 3
app worker "queue:work --queue=sign-in,default,bundles"
docker run -d --name "vci-preview-$name" --network host --restart unless-stopped \
  --health-cmd "wget -q -O /dev/null http://127.0.0.1:$port/up" --health-interval 30s --health-retries 3 \
  -v "$run/nginx.conf:/etc/nginx/conf.d/default.conf:ro" nginx:alpine >/dev/null
for _ in $(seq 1 60); do curl -fsS "$url/up" >/dev/null 2>&1 && break; sleep 1; done

# Ada's token, for the MCP server.
user_token=vcu_preview_${slug}_ada
psql "$base/$db" -qc "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, created_at, updated_at)
  SELECT id, 'Preview', '$(printf %s "$user_token" | sha256sum | cut -d' ' -f1)', 'vcu', now(), now()
  FROM users WHERE email = 'ada@example.com'"

mcp() {
  local tool=$1 args=$2 out
  out=$(curl -fsS -H "authorization: Bearer $user_token" -H 'content-type: application/json' \
    -H 'accept: application/json, text/event-stream' "$url/mcp" \
    -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"$tool\",\"arguments\":$args}}")
  if grep -q '"isError":true' <<<"$out"; then echo "$tool failed: $out" >&2; return 1; fi
  printf '%s\n' "$out"
}

project_name=
project_token=
project() {
  local org=${1%%/*} slug=${1#*/} token
  mcp create_project "{\"org\":\"$org\",\"name\":\"$slug\",\"slug\":\"$slug\"}" >/dev/null
  token=vci_preview_${slug//-/_}_$RANDOM$RANDOM
  psql "$base/$db" -qc "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at)
    SELECT p.id, 'Preview', '$(printf %s "$token" | sha256sum | cut -d' ' -f1)', 'vci', now(), now()
    FROM projects p JOIN organizations o ON o.id = p.organization_id WHERE o.slug = '$org' AND p.slug = '$slug'"
  project_name=$1
  project_token=$token
}

png() {
  python3 -I - "$@" <<'PY'
import struct, sys, zlib
path, r, g, b = sys.argv[1], *map(int, sys.argv[2:5])
w, h = (int(sys.argv[5]), int(sys.argv[6])) if len(sys.argv) > 6 else (480, 320)
row = b"\x00" + bytes((r, g, b)) * w
def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
data = zlib.compress(row * h, 9)
open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                      + chunk(b"IDAT", data) + chunk(b"IEND", b""))
PY
}

# draw_py <args>: run the Python on stdin after previews/canvas.py's drawing helpers (blank, box, save_png).
draw_py() {
  { cat "${BASH_SOURCE[0]%/*}/previews/canvas.py"; cat; } | python3 -I - "$@"
}

send() {
  local branch=$1 commit=$2 dir=$3 pr=${4:-} id
  export CI=true VISUALCI_API_URL=$url VISUALCI_TOKEN=$project_token VISUALCI_BRANCH=$branch VISUALCI_COMMIT=$commit
  if [ -n "$pr" ]; then export VISUALCI_PR=$pr VISUALCI_BASE_BRANCH=main; else unset VISUALCI_PR VISUALCI_BASE_BRANCH; fi
  id=$(./visualci build create 2>/dev/null)
  VISUALCI_BUILD_ID=$id ./visualci upload "$dir" >/dev/null 2>&1
  VISUALCI_BUILD_ID=$id ./visualci build finalize --wait --timeout 300 >/dev/null 2>&1 || true
  curl -fsS -H "authorization: Bearer $project_token" "$url/api/v1/builds/$id" |
    python3 -I -c 'import json,sys; print(json.load(sys.stdin)["number"])'
}

approve() {
  mcp review "{\"project\":\"$project_name\",\"build\":$1,\"action\":\"approve\",\"note\":\"preview setup\"}" >/dev/null
}

sql() { psql "$base/$db" -qc "$1"; }

open_path=/
open_at() { open_path=$1; }
shoot_paths=()
shoot() { shoot_paths+=("$1"); }

# shellcheck source=/dev/null
. "$setup" "$run/work"

for path in ${shoot_paths[@]+"${shoot_paths[@]}"}; do echo "shoot: $path"; done

echo "http://$(hostname -s).hs:$port/preview.html?to=$open_path"
