#!/usr/bin/env bash
# Whether a crate's version is already on crates.io, for release.yml's publish jobs. Prints "yes" (crates.io answers
# 200) or "no" (404). Any other answer is retried a few times, as is a dropped connection or a timeout, honouring a
# 429's Retry-After. If no attempt gets 200 or 404, it fails with an ::error:: naming the last status. Before this,
# a 429 counted as "not published", so the job tried to publish a version crates.io already had (run 52460693315).
#
#   scripts/release/crate_published.sh <crate> <version>
set -euo pipefail
crate=${1:?usage: scripts/release/crate_published.sh <crate> <version>}
version=${2:?usage: scripts/release/crate_published.sh <crate> <version>}
url="https://crates.io/api/v1/crates/$crate/$version"
# Without --fail a 404 is an answer, not an error, so --retry-all-errors repeats only failed connections and
# timeouts, while --retry itself repeats 408, 429 and 5xx answers.
code=$(curl -sS -o /dev/null -w '%{http_code}' -A "$crate release (github.com/DocSpring/visualci)" \
  --max-time 30 --retry 5 --retry-all-errors --retry-max-time 300 "$url") || true
case "$code" in
  200) echo yes ;;
  404) echo no ;;
  *)
    echo "::error::crates.io answered ${code:-nothing} for $crate $version after retries ($url)," \
      "so this job can't tell whether that version is published" >&2
    exit 1
    ;;
esac
