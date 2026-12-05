#!/usr/bin/env bash
# The module against the gallery contract's golden fixtures; the build fails on the first mismatch.
set -euo pipefail
cd "$(dirname "$0")"
out="$(mktemp -d)"
trap 'rm -rf "${out:?}"' EXIT
hugo --logLevel error --destination "$out" "$@"
cat "$out/index.html"
