#!/usr/bin/env bash
# Pulls each image given, retrying with backoff, so a registry hiccup doesn't fail the job. CI pulls its images from
# ghcr.io/docspring/visualci/mirror by digest (.github/mirror.txt); log in to ghcr.io first.
set -euo pipefail
for image in "$@"; do
  for attempt in 1 2 3 4 5; do
    docker pull -q "$image" && continue 2
    [ "$attempt" = 5 ] || { echo "pulling $image failed (attempt $attempt); retrying in $((attempt * 10)) s" >&2; sleep $((attempt * 10)); }
  done
  echo "::error::could not pull $image" >&2
  exit 1
done
