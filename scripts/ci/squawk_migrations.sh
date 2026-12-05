#!/usr/bin/env bash
# Squawk (.squawk.toml) on the SQL of each migration added since a base commit, or of the migrations named. The SQL
# lives in Rust strings (raw-string consts, or literals passed straight to tx.query), so each file's are copied into a
# .sql file first; a migration whose SQL can't be found that way (a format! string) fails. Old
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

# Rust string escapes in a plain "..." literal: a backslash-newline drops the newline and the next line's indent.
ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}


def plain(body):
    body = re.sub(r"\\\n\s*", "", body)
    return re.sub(r"\\(.)", lambda m: ESCAPES.get(m.group(1), m.group(0)), body)


out, failed = sys.argv[1], False
for path in sys.argv[2:]:
    source = open(path).read()
    # Raw strings anywhere (the SQL consts), and plain strings passed straight to .query(...).
    parts = [m.group(2) for m in re.finditer(r'\br(#*)"(.*?)"\1', source, re.S)]
    parts += [plain(m.group(1)) for m in re.finditer(r'\.query\(\s*"((?:[^"\\]|\\.)*)"', source, re.S)]
    sql = "\n".join(p if p.rstrip().endswith(";") else p.rstrip() + ";" for p in parts if p.strip())
    if not sql.strip():
        print(f"{path}: no SQL found. Write it as a literal string, in a raw-string const or passed straight to "
              "tx.query(...), so Squawk can read it (a format! string can't be checked).", file=sys.stderr)
        failed = True
    open(os.path.join(out, os.path.basename(path)[:-3] + ".sql"), "w").write(sql + "\n")
sys.exit(1 if failed else 0)
PY
squawk --config .squawk.toml "$out"/*.sql
echo "Squawk: ${#files[@]} new migrations clean."
