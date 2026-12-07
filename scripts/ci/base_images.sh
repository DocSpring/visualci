#!/usr/bin/env bash
# The images job's build-contexts for the Dockerfiles' base images: each `FROM <image>:<tag>@sha256:<index>` (the one
# place a base image's version is written, which Renovate updates) is built from its linux/amd64 copy in
# ghcr.io/docspring/visualci/mirror, so a Docker Hub outage can't stop a deploy. .github/workflows/mirror.yml copies
# each one there as <image>:<tag>--<first 16 hex of the index digest>, a tag only main writes, from that exact index.
# A digest not copied yet (a Renovate pull request, or main racing mirror.yml on the push that bumps it) builds from
# Docker Hub at the same digest, with a warning.
#
#   scripts/ci/base_images.sh        prints the build-contexts lines (and writes them to $GITHUB_OUTPUT as `contexts`)
#   scripts/ci/base_images.sh refs   prints each FROM image once (<image>:<tag>@sha256:<index>), for mirror.yml
#
# Fails when a FROM line names an image without a digest (stage names and `scratch` aside), or when an image that
# .github/mirror.txt also lists for the workflows (the Rust toolchain's image) is at another digest there.
# Log in to ghcr.io first.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
mirror=ghcr.io/docspring/visualci/mirror
status=0

# FROM lines that name a registry image: not `scratch`, and not a stage an earlier `AS` named.
refs=$(awk 'toupper($1) == "FROM" {
    image = $2; for (i = 2; i <= NF; i++) if ($i !~ /^--/) { image = $i; break }
    if (image != "scratch" && !(image in stage)) print FILENAME ": " image
    for (i = 1; i < NF; i++) if (toupper($i) == "AS") stage[$(i + 1)] = 1
  }' "$root"/docker/*.Dockerfile)
while IFS= read -r line; do
  ref=${line#*: }
  if ! [[ "$ref" =~ ^[a-z0-9._/-]+:[A-Za-z0-9._-]+@sha256:[0-9a-f]{64}$ ]]; then
    echo "::error::${line%%: *}: FROM $ref has no digest: write it as <image>:<tag>@sha256:<digest> (the multi-platform index's)"
    status=1
  fi
done <<<"$refs"
[ "$status" = 0 ] || exit 1
if [ "${1:-}" = refs ]; then
  cut -d' ' -f2 <<<"$refs" | sort -u
  exit 0
fi

digest_of() {
  docker buildx imagetools inspect "$1" --format '{{json .Manifest}}' 2>/dev/null |
    python3 -I -c 'import json, sys; print(json.load(sys.stdin)["digest"])' 2>/dev/null
}

contexts=$(cut -d' ' -f2 <<<"$refs" | sort -u | while read -r ref; do
  name=${ref%%@*} index=${ref#*@sha256:}
  image=${name%%:*}
  if copy=$(digest_of "$mirror/$name--${index:0:16}"); then
    # The workflows' copy of the same image (mirror.txt) must be these bytes too.
    listed=$(awk -v n="$name" '$1 == n { sub(/.*@/, "", $2); print $2 }' "$root/.github/mirror.txt")
    if [ -n "$listed" ] && [ "$listed" != "$copy" ]; then
      echo "::error::$name: the Dockerfiles' $ref is $copy on linux/amd64, but .github/mirror.txt has $listed: bump both" >&2
      exit 1
    fi
    echo "$ref=docker-image://$mirror/$image@$copy"
  else
    echo "::warning::$ref isn't in the mirror yet ($mirror/$name--${index:0:16}): building from Docker Hub" >&2
    library=$image
    [[ "$image" == */* ]] || library=library/$image
    echo "$ref=docker-image://docker.io/$library@sha256:$index"
  fi
done)
printf '%s\n' "$contexts"
if [ -n "${GITHUB_OUTPUT:-}" ]; then
  { echo "contexts<<CONTEXTS"; echo "bin=tmp/bin"; printf '%s\n' "$contexts"; echo CONTEXTS; } >>"$GITHUB_OUTPUT"
fi
