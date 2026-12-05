#!/usr/bin/env bash
# Squawk (.squawk.toml) on the SQL of each migration added since a base commit, or of the migrations named. The SQL
# lives in Rust raw strings (`r"..."`, `r#"..."#`), so each file's strings are copied into a .sql file first. Old
# migrations aren't checked: production ran them long ago. Silence one finding with `-- squawk-ignore <rule>` above the
# statement, listed with its reason in scripts/ci/suppressions.txt.
#
#   scripts/ci/squawk_migrations.sh <base commit>
#   scripts/ci/squawk_migrations.sh --files <migration.rs>...
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
if [ "${1-}" = --files ]; then
  shift
  files=("$@")
else
  mapfile -t files < <(git diff --name-only --diff-filter=A "${1:?base commit}" -- 'app/database/migrations/*.rs')
fi
if [ ${#files[@]} -eq 0 ]; then
  echo "Squawk: no new migrations."
  exit 0
fi
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
python3 - "$out" "${files[@]}" <<'PY'
import os, re, sys
out = sys.argv[1]
for path in sys.argv[2:]:
    source = open(path).read()
    parts = [m.group(2) for m in re.finditer(r'\br(#*)"(.*?)"\1', source, re.S)]
    sql = "\n".join(p if p.rstrip().endswith(";") else p.rstrip() + ";" for p in parts if p.strip())
    open(os.path.join(out, os.path.basename(path)[:-3] + ".sql"), "w").write(sql + "\n")
PY
squawk --config .squawk.toml "$out"/*.sql
echo "Squawk: ${#files[@]} new migrations clean."
