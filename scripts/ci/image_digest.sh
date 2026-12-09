#!/usr/bin/env bash
# Prints an image's manifest digest, or nothing when the registry says it doesn't exist. Any other error (a registry
# hiccup: an EOF, a timeout, a 5xx) is retried, and if the last try fails too, this fails: a lookup that errored must
# never read as "not there", or the images job rebuilds the renderer it meant to reuse and restarts the renderers.
#
#   scripts/ci/image_digest.sh <image ref>    (log in to the registry first; IMAGE_DIGEST_RETRY_DELAY scales the waits)
set -euo pipefail
ref=${1:?usage: image_digest.sh <image ref>}
delay=${IMAGE_DIGEST_RETRY_DELAY:-5}
err=$(mktemp)
trap 'rm -f "$err"' EXIT
for attempt in 1 2 3 4; do
  # The JSON on stdout alone: a warning on stderr mustn't spoil a lookup that worked
  if json=$(docker buildx imagetools inspect "$ref" --format '{{json .Manifest}}' 2>"$err"); then
    python3 -I -c 'import json, sys; print(json.loads(sys.argv[1])["digest"])' "$json"
    exit 0
  fi
  out=$(cat "$err")
  # Only the registry's answer that the reference doesn't exist (buildx: "ERROR: <ref>: not found", or "manifest
  # unknown"), never a shell's "docker: command not found" or an error page that happens to say "not found"
  if grep -qE '^ERROR: [^ ]+: not found$|manifest unknown' <<<"$out"; then exit 0; fi
  if [ "$attempt" != 4 ]; then
    echo "looking up $ref failed (attempt $attempt); retrying in $((attempt * delay)) s: $out" >&2
    sleep $((attempt * delay))
  fi
done
echo "::error::couldn't look up $ref after 4 tries: $out" >&2
exit 1
