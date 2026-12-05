#!/usr/bin/env bash
# app/'s migrations, checked before they reach a deployed database (ported from fleetlayer's scripts/check-migrations,
# sc-9611). Migrations run in name order and a database records each one by name, so:
# - each is named YYYY_MM_DD_HHMMSS_snake_case.rs;
# - against a base commit (CI gives the push's or the pull request's base; default origin/main): every migration the
#   base has is still there under the same name and unchanged (deployed databases have applied it, and never run it
#   again: a fix is a new migration), and every new one sorts after
#   all of them. Two sessions that each add a migration on their own branch: whoever rebases second renames theirs to
#   a later timestamp, or it would run before one production already applied.
#
#   scripts/ci/check_migrations.sh [<base commit>]
set -euo pipefail
# Byte order, as the migrations macro sorts them (a locale's collation can order `_ab` and `_a_c` the other way).
export LC_ALL=C
cd "$(git rev-parse --show-toplevel)"
dir=app/database/migrations
base=${1-origin/main}
pattern='^[0-9]{4}_[0-9]{2}_[0-9]{2}_[0-9]{6}_[a-z0-9_]+\.rs$'

now=$(find "$dir" -maxdepth 1 -type f -name '*.rs' -printf '%f\n' | LC_ALL=C sort)
bad=$(grep -vE "$pattern" <<<"$now" || true)
if [ -n "$bad" ]; then
  echo "check_migrations: not named YYYY_MM_DD_HHMMSS_snake_case.rs: $bad" >&2
  exit 1
fi

if [ -z "$base" ] || ! git cat-file -e "$base^{commit}" 2>/dev/null; then
  echo "check_migrations: $(wc -l <<<"$now") migrations, all named right (no base to compare with)."
  exit 0
fi
before=$(git ls-tree --name-only "$base" "$dir/" | xargs -rn1 basename | grep -E "$pattern" | LC_ALL=C sort || true)
while IFS= read -r f; do
  [ -n "$f" ] || continue
  if ! grep -qxF "$f" <<<"$now"; then
    echo "check_migrations: $f is on $base already, so deployed databases may have applied it: never rename or remove it" >&2
    exit 1
  fi
done <<<"$before"
changed=$(git diff --name-only --diff-filter=M "$base" -- "$dir/" | xargs -rn1 basename)
if [ -n "$changed" ]; then
  echo "check_migrations: changed since $base, which deployed databases already ran and won't run again: $changed. Put the change in a new migration." >&2
  exit 1
fi
last=$(tail -n1 <<<"$before")
new=0
while IFS= read -r f; do
  grep -qxF "$f" <<<"$before" && continue
  new=$((new + 1))
  if [ -n "$last" ] && [[ ! "$f" > "$last" ]]; then
    echo "check_migrations: $f is new, but $base already has $last, which sorts after it: give it a later timestamp" >&2
    exit 1
  fi
done <<<"$now"
echo "check_migrations: $(wc -l <<<"$now") migrations, named right; $new new since $base, all after its last ($last)."
