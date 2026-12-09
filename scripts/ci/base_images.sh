#!/usr/bin/env bash
# The images job's build-contexts for the Dockerfiles' base images: each `FROM <image>:<tag>@sha256:<index>` (the one
# place a base image's version is written) is built from its linux/amd64 copy in ghcr.io/docspring/visualci/mirror, so
# a Docker Hub outage can't stop a deploy. .github/workflows/mirror.yml copies each one there as
# <image>:<tag>--<first 16 hex of the index digest>, a tag only main writes, from that exact index. A digest not copied
# yet (a Renovate pull request, or main racing mirror.yml on the push that bumps it) builds from Docker Hub at the same
# digest, with a warning.
#
#   scripts/ci/base_images.sh        prints the build-contexts lines (and writes them to $GITHUB_OUTPUT as `contexts`)
#   scripts/ci/base_images.sh refs   prints each FROM image once (<image>:<tag>@sha256:<index>), for mirror.yml
#
# Fails when a FROM line names an image without a digest (stage names and `scratch` aside), and when the Rust toolchain
# disagrees: the rust FROMs, the rust line in .github/mirror.txt (the workflows' container) and rust-toolchain.toml's
# channel must name the same version, and mirror.txt's digest and every workflow's rust image must be the FROMs'
# linux/amd64 image. Log in to ghcr.io first.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
mirror=ghcr.io/docspring/visualci/mirror
status=0

# FROM lines that name a registry image: not `scratch`, and not a stage an earlier `AS` in the same file named.
refs=$(awk 'FNR == 1 { delete stage }
  toupper($1) == "FROM" {
    image = ""; for (i = 2; i <= NF; i++) if ($i !~ /^--/) { image = $i; break }
    if (tolower(image) != "scratch" && !(tolower(image) in stage)) print FILENAME "\t" image
    for (i = 2; i < NF; i++) if (toupper($i) == "AS") stage[tolower($(i + 1))] = 1
  }' "$root"/docker/*.Dockerfile)
while IFS=$'\t' read -r file ref; do
  if ! [[ "$ref" =~ ^[a-z0-9._/-]+:[A-Za-z0-9._-]+@sha256:[0-9a-f]{64}$ ]]; then
    echo "::error::$file: FROM $ref has no digest: write it as <image>:<tag>@sha256:<digest> (the multi-platform index's)"
    status=1
  fi
done <<<"$refs"
[ "$status" = 0 ] || exit 1
unique=$(cut -f2 <<<"$refs" | sort -u)
if [ "${1:-}" = refs ]; then
  printf '%s\n' "$unique"
  exit 0
fi

# An image's manifest digest, or nothing when the registry says it doesn't exist; any other error, after retries, fails.
digest_of() {
  local out
  for attempt in 1 2 3; do
    if out=$(docker buildx imagetools inspect "$1" --format '{{json .Manifest}}' 2>&1); then
      python3 -I -c 'import json, sys; print(json.loads(sys.argv[1])["digest"])' "$out"
      return 0
    fi
    if grep -qiE 'not found|manifest unknown' <<<"$out"; then return 0; fi
    [ "$attempt" = 3 ] || sleep $((attempt * 5))
  done
  echo "::error::couldn't read $1: $out" >&2
  return 1
}

# The linux/amd64 image of a multi-platform index.
amd64_of() {
  local out
  out=$(docker buildx imagetools inspect "$1" --raw) || return 1
  python3 -I -c 'import json, sys
m = json.loads(sys.argv[1])
print(next(x["digest"] for x in m["manifests"] if x.get("platform", {}).get("os") == "linux" and x["platform"].get("architecture") == "amd64"))' "$out"
}

hub() {
  local image=$1
  [[ "$image" == */* ]] || image=library/$image
  echo "docker.io/$image"
}

contexts=
while read -r ref; do
  name=${ref%%@*} index=${ref#*@sha256:}
  image=${name%%:*} tag=${name#*:}
  copy=$(digest_of "$mirror/$name--${index:0:16}")
  if [ -n "$copy" ]; then
    contexts+="$ref=docker-image://$mirror/$image@$copy"$'\n'
  else
    echo "::warning::$ref isn't in the mirror yet ($mirror/$name--${index:0:16}): building from Docker Hub" >&2
    contexts+="$ref=docker-image://$(hub "$image")@sha256:$index"$'\n'
  fi
  if [ "$image" = rust ]; then
    channel=$(sed -n 's/^channel *= *"\(.*\)"/\1/p' "$root/rust-toolchain.toml")
    listed=$(awk '$1 ~ /^rust:/ { print $1, $2 }' "$root/.github/mirror.txt")
    amd64=${copy:-$(amd64_of "$(hub rust)@sha256:$index")}
    if [ "${tag%%-*}" != "$channel" ]; then
      echo "::error::the Dockerfiles' $ref is Rust ${tag%%-*}, but rust-toolchain.toml's channel is $channel" >&2
      exit 1
    fi
    if [ "${listed%% *}" != "$name" ] || [ "${listed##*@}" != "$amd64" ]; then
      echo "::error::.github/mirror.txt's rust line ($listed) isn't the Dockerfiles' $name at $amd64 (linux/amd64): bump both" >&2
      exit 1
    fi
    # Every reference to the mirror's rust image in the workflows, in whatever form it's written (an `image:` line,
    # quoted, with a comment, a matrix list, the `container:` shorthand): a stale one anywhere fails. A reference
    # starts with the version, so the images job's grep for the prefix in its own text doesn't count.
    containers=$(cat "$root"/.github/workflows/*.yml | tr -d '\r' | grep -o "$mirror/rust:[0-9][^ \"'#]*" | sort -u || true)
    if [ -z "$containers" ]; then
      echo "::error::no workflow names a $mirror/rust image: the toolchain check has nothing to compare" >&2
      exit 1
    fi
    while read -r container; do
      if [ "$container" != "$mirror/$name@$amd64" ]; then
        echo "::error::a workflow's rust image ($container) isn't $mirror/$name@$amd64: bump it with the toolchain" >&2
        exit 1
      fi
    done <<<"$containers"
  fi
done <<<"$unique"
printf '%s' "$contexts"
if [ -n "${GITHUB_OUTPUT:-}" ]; then
  { echo "contexts<<CONTEXTS"; echo "bin=tmp/bin"; printf '%s' "$contexts"; echo CONTEXTS; } >>"$GITHUB_OUTPUT"
fi
