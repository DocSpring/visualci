#!/usr/bin/env bash
# The CircleCI orb, ready to publish for a released CLI: a copy of clients/circleci-orb/orb.yml with every `version`
# default set to that release, and the install command's pinned version and the SHA-256 of each platform's archive
# filled in (sc-9474). Each archive is downloaded from the GitHub release and checked with `gh attestation verify`
# against DocSpring/visualci's release workflow first, so only an archive that workflow built gets pinned. The copy
# goes through scripts/ci/check_orb.py too. The repository's own orb.yml keeps those values empty, so it installs
# nothing until it's published this way.
#
#   scripts/release/orb.sh <CLI version> [out file, default target/orb/orb.yml]
#
# Then, with a CircleCI token for the DocSpring organization (clients/circleci-orb/README.md):
#   circleci orb validate target/orb/orb.yml && circleci orb publish target/orb/orb.yml docspring/visualci@<orb version>
set -euo pipefail
version=${1:?usage: scripts/release/orb.sh <CLI version> [out file]}
version=${version#v}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "orb.sh: $version isn't a CLI version like 0.2.42" >&2; exit 1; }
root=$(cd "$(dirname "$0")/../.." && pwd)
out=${2:-$root/target/orb/orb.yml}
repo=DocSpring/visualci
targets=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl aarch64-apple-darwin x86_64-apple-darwin x86_64-pc-windows-msvc)
command -v gh >/dev/null || { echo "orb.sh: needs the GitHub CLI (gh) to check each archive's attestation" >&2; exit 1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
sums=()
for target in "${targets[@]}"; do
  case $target in
    *-windows-*) archive=visualci-$target.zip ;;
    *) archive=visualci-$target.tar.gz ;;
  esac
  curl -fsSL --retry 3 -o "$tmp/$archive" "https://github.com/$repo/releases/download/v$version/$archive"
  gh attestation verify "$tmp/$archive" --repo "$repo" --signer-workflow "$repo/.github/workflows/release.yml" >/dev/null ||
    { echo "orb.sh: $archive (v$version) has no attestation from $repo's release workflow: not pinning it" >&2; exit 1; }
  sum=$(sha256sum "$tmp/$archive" 2>/dev/null || shasum -a 256 "$tmp/$archive")
  sums+=("$target=${sum%% *}")
  echo "$archive: ${sum%% *} (attested)"
done

mkdir -p "$(dirname "$out")"
python3 - "$root/clients/circleci-orb/orb.yml" "$out" "$version" "${sums[@]}" <<'PY'
import re, sys
src, out, version, *sums = sys.argv[1:]
s = open(src).read()
s, n = re.subn(r'(\n\s+version:\n\s+type: string\n\s+default: )"\d+\.\d+\.\d+"', rf'\g<1>"{version}"', s)
assert n == 4, f"expected 4 version defaults, found {n}"
s, n = re.subn(r'\n(\s+)pinned=""\n', rf'\n\g<1>pinned="{version}"\n', s)
assert n == 1, f"expected one pinned=\"\" line, found {n}"
for pair in sums:
    target, sha = pair.split("=")
    s, n = re.subn(rf'\n(\s+){re.escape(target)}\) want="" ;;', rf'\n\g<1>{target}) want="{sha}" ;;', s)
    assert n == 1, f"expected one want line for {target}, found {n}"
assert 'want=""' not in s.split("pinned=")[1].split("esac")[0], "a platform has no SHA-256"
open(out, "w").write(s)
PY
python3 "$root/scripts/ci/check_orb.py" "$out"
echo "Wrote $out for CLI $version."
