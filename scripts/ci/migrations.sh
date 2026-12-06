#!/usr/bin/env bash
# CI's migrations job, and `mise run ci:migrations`: the migration-safety checker's own tests, then the migrations a
# change adds, against the base (scripts/ci/checks.sh: CI's BASE, else where this branch left origin/main).
# Migrations run in file-name order and are recorded by name, so one already on the base is never renamed or edited,
# and a new one sorts after all of the base's. They run before the rollout, so the release still serving must work with
# the new schema: a new migration mustn't drop, rename or retype what the base's code reads (migration_safety.py; 4 Dec
# 2026, a dropped column failed requests for ~20 s). Squawk lints the new ones' SQL (.squawk.toml). With no base to
# compare with (a new branch, a force-push), only the migrations' names are checked, and Squawk those main doesn't have.
set -uo pipefail
cd "$(git rev-parse --show-toplevel)" || exit 1
# shellcheck source=scripts/ci/checks.sh
. scripts/ci/checks.sh
base=$(base_commit)

check migration-safety-tests python3 -m unittest scripts/ci/test_migration_safety.py
if [ -z "$base" ]; then
  echo "${GITHUB_ACTIONS:+::warning::}No earlier commit to compare the migrations with (${BASE:-none}): only their names, and Squawk on those main doesn't have, are checked."
  check migration-names scripts/ci/check_migrations.sh ""
  check squawk scripts/ci/squawk_migrations.sh --files app/database/migrations/*.rs
else
  check migration-names scripts/ci/check_migrations.sh "$base"
  check migration-safety python3 scripts/ci/migration_safety.py "$base"
  check squawk scripts/ci/squawk_migrations.sh "$base"
fi
checks_done
