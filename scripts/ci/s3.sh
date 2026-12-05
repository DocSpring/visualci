#!/usr/bin/env bash
# Starts RustFS for a CI job's blob store on a free host port, and points the job's later steps at it
# (VISUALCI_S3_ENDPOINT for scripts/ci/visual.sh and scripts/journeys/run.sh, VISUALCI_APP_TEST_S3_ENDPOINT for app's
# tests). Never a fixed port: a runner can keep an earlier job's container, and two jobs can share a host (5 Dec 2026,
# run 47533443138: "port 59000 ... address already in use"). Log in to ghcr.io first.
set -euo pipefail
image=ghcr.io/docspring/visualci/mirror/rustfs:1.0.6@sha256:0dff1515b3c52b5ce8c5df2263420c7f93ae1c5d07cca79e19e57cff86b84c85
"$(dirname "$0")/pull.sh" "$image"
name="s3-${GITHUB_RUN_ID:-local}-${GITHUB_RUN_ATTEMPT:-1}-${GITHUB_JOB:-job}"
docker rm -f "$name" >/dev/null 2>&1 || true
docker run -d --rm --name "$name" -p 127.0.0.1::9000 \
  -e RUSTFS_ACCESS_KEY=visualci -e RUSTFS_SECRET_KEY=visualci-dev-secret "$image" >/dev/null
port=$(docker port "$name" 9000/tcp | head -1 | sed 's/.*://')
endpoint="http://127.0.0.1:$port"
for _ in $(seq 1 30); do curl -s -o /dev/null "$endpoint/" && break; sleep 1; done
curl -s -o /dev/null "$endpoint/" || { echo "::error::RustFS didn't answer on $endpoint"; docker logs "$name" | tail -20; exit 1; }
echo "RustFS ($name) on $endpoint"
if [ -n "${GITHUB_ENV:-}" ]; then
  { echo "VISUALCI_S3_ENDPOINT=$endpoint"; echo "VISUALCI_APP_TEST_S3_ENDPOINT=$endpoint"; } >>"$GITHUB_ENV"
fi
