#!/usr/bin/env bash
# Squawk (.squawk.toml) on the SQL of each migration added since a base commit, or of the migrations named that main
# doesn't have yet. The SQL lives in Rust strings (raw strings, string literals in a const, or literals passed straight
# to tx.query), so each file's are copied into a .sql file first; a migration whose SQL can't be found that way (a
# format! string) fails. A migration that takes the connection (`migrate(db: &AnyConnection)`) runs outside a
# transaction, so its SQL is linted with --no-assume-in-transaction (.squawk.toml assumes one). Migrations on main aren't checked: production ran them long ago, and they're never edited, so
# a finding there couldn't be fixed or silenced. That holds for --files too, so the pre-commit hook run with
# --all-files checks what CI checks (6 Dec 2026: it read every migration and failed on one from before this check).
# Silence one finding with `-- squawk-ignore <rule>` above the statement, listed with its reason in
# scripts/ci/suppressions.txt.
#
#   scripts/ci/squawk_migrations.sh <base commit>
#   scripts/ci/squawk_migrations.sh --files <migration.rs>...
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
if [ "${1-}" = --files ]; then
  shift
  files=()
  main=$(git rev-parse -q --verify origin/main || true)
  for f in "$@"; do
    if [ -n "$main" ] && git cat-file -e "$main:$f" 2>/dev/null; then continue; fi
    files+=("$f")
  done
else
  mapfile -t files < <(git diff --name-only --diff-filter=A "${1:?base commit}" -- 'app/database/migrations/*.rs')
fi
if [ ${#files[@]} -eq 0 ]; then
  echo "Squawk: no new migrations."
  exit 0
fi
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
mkdir "$out/tx" "$out/connection"
python3 - "$out" "${files[@]}" <<'PY'
import os, re, sys

# Rust string escapes in a plain "..." literal: a backslash-newline drops the newline and the next line's indent.
ESCAPES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}


def plain(body):
    body = re.sub(r"\\\n\s*", "", body)
    return re.sub(r"\\(.)", lambda m: ESCAPES.get(m.group(1), m.group(0)), body)


# A string in a const is SQL when it starts with a statement (a table name in a const isn't)
SQL_START = re.compile(r"\s*(--[^\n]*\n\s*)*(ALTER|ANALYZE|COMMENT|CREATE|DELETE|DO|DROP|GRANT|INSERT|LOCK|REINDEX|"
                       r"REVOKE|SELECT|SET|TRUNCATE|UPDATE|VACUUM|WITH)\b", re.I)

out, failed = sys.argv[1], False
for path in sys.argv[2:]:
    source = open(path).read()
    # Raw strings anywhere (the SQL consts), plain strings in a const that are SQL (an array of steps), and plain
    # strings passed straight to .query(...). Raw strings are blanked before the consts are read, so a quoted word in
    # their SQL ("order", a JSON default, a comment) isn't taken for a string of its own.
    literal = r'"((?:[^"\\]|\\.)*)"'
    raw = re.compile(r'\br(#*)"(.*?)"\1', re.S)
    parts = [m.group(2) for m in raw.finditer(source)]
    rest = raw.sub('r""', source)
    for const in re.finditer(r'^\s*(?:pub(?:\([^)]*\))?\s+)?const\s+\w+\s*:[^=]*=(.*?);\s*$', rest, re.S | re.M):
        strings = [plain(m.group(1)) for m in re.finditer(literal, const.group(1), re.S)]
        parts += [p for p in strings if SQL_START.match(p)]
    parts += [plain(m.group(1)) for m in re.finditer(r'\.query\(\s*' + literal, source, re.S)]
    sql = "\n".join(p if p.rstrip().endswith(";") else p.rstrip() + ";" for p in parts if p.strip())
    if not sql.strip():
        print(f"{path}: no SQL found. Write it as a literal string, in a const or passed straight to tx.query(...), "
              "so Squawk can read it (a format! string can't be checked).", file=sys.stderr)
        failed = True
    # Outside a transaction when the migration takes the connection rather than a transaction
    # (any shared reference to a type named AnyConnection, as laravel-rust's macro takes it)
    connection = r"fn migrate\s*\(\s*(?:mut\s+)?\w+\s*:\s*&\s*(?:'\w+\s+)?(?:[\w:]+::)?AnyConnection\b"
    kind = "connection" if re.search(connection, source) else "tx"
    open(os.path.join(out, kind, os.path.basename(path)[:-3] + ".sql"), "w").write(sql + "\n")
sys.exit(1 if failed else 0)
PY
status=0
shopt -s nullglob
tx=("$out"/tx/*.sql) connection=("$out"/connection/*.sql)
if [ ${#tx[@]} -gt 0 ]; then squawk --config .squawk.toml "${tx[@]}" || status=1; fi
if [ ${#connection[@]} -gt 0 ]; then
  squawk --config .squawk.toml --no-assume-in-transaction "${connection[@]}" || status=1
fi
[ "$status" -eq 0 ] || exit 1
echo "Squawk: ${#files[@]} new migrations clean."
