#!/usr/bin/env python3
"""Fail when a new migration drops, renames or retypes a column or table that the release still serving reads.

ArgoCD runs migrations before the rollout, so for some seconds the previous release's pods serve against the new
schema. On 4 Dec 2026 a migration dropped organizations.setup_dismissed_at while those pods still selected it: every
request that loaded an organization answered 500 for about 20 s, a new user's first build among them. So a migration
must work with the code before it (expand, then contract): add the new column and copy the data in one release, stop
reading the old one, and drop it in a later release, once the code on main no longer names it.

Usage: migration_safety.py <base-ref>   (the commit the release serving was built from: a pull request's base, or the
previous main). Checks the migrations added since <base-ref> under app/database/migrations against app/src at
<base-ref>. A name the old code uses for something else can be let through with a line in the migration:
`-- contract: <name>: <why the release serving doesn't read it>`.
"""

import re
import subprocess
import sys

MIGRATIONS = "app/database/migrations/"
CODE = "app/src"

IDENT = r'"?([A-Za-z_][A-Za-z0-9_]*)"?'


def sql_of(source):
    """The SQL in a migration: its Rust string literals (raw `r#"…"#` and plain `"…"`), one statement list. Splitting
    the whole file on `;` would start every statement with Rust code (`const SCHEMA …`, `pub async fn …`), and no
    statement would match."""
    literals = [m.group(2) for m in re.finditer(r'r(#*)"(.*?)"\1', source, flags=re.S)]
    rest = re.sub(r'r(#*)".*?"\1', " ", source, flags=re.S)
    rest = re.sub(r"//[^\n]*", " ", rest)
    # A plain string's `\` line continuation drops the newline and the next line's indentation, as Rust does.
    literals += [
        re.sub(r"\\\n\s*", "", m.group(1)).replace('\\"', '"')
        for m in re.finditer(r'"((?:[^"\\]|\\.)*)"', rest, flags=re.S)
    ]
    return ";\n".join(literals)


def strip_comments(sql):
    sql = re.sub(r"/\*.*?\*/", " ", sql, flags=re.S)
    return re.sub(r"--[^\n]*", " ", sql)


def removed_names(source):
    """(kind, name, statement) for each column or table the migration drops, renames or retypes."""
    out = []
    for statement in strip_comments(source).split(";"):
        s = " ".join(statement.split())
        table = re.match(r"(?i)ALTER TABLE (?:IF EXISTS )?(?:ONLY )?" + IDENT, s)
        if table:
            for m in re.finditer(r"(?i)\bDROP (?:COLUMN )?(?:IF EXISTS )?" + IDENT, s):
                if m.group(1).upper() in ("CONSTRAINT", "DEFAULT", "NOT", "INDEX"):
                    continue
                out.append(("column", m.group(1), s))
            for m in re.finditer(r"(?i)\bRENAME (?:COLUMN )?" + IDENT + r" TO\b", s):
                if m.group(1).upper() in ("CONSTRAINT", "TO"):
                    continue
                out.append(("column", m.group(1), s))
            for m in re.finditer(r"(?i)\bALTER (?:COLUMN )?" + IDENT + r" (?:SET DATA )?TYPE\b", s):
                out.append(("column", m.group(1), s))
            if re.search(r"(?i)\bRENAME TO\b", s):
                out.append(("table", table.group(1), s))
            # A required column with no default: the old release's inserts into the table leave it out and fail.
            for m in re.finditer(r"(?i)\bADD (?:COLUMN )?(?:IF NOT EXISTS )?" + IDENT + r"([^,]*)", s):
                spec = m.group(2).upper()
                if re.search(r"\bNOT NULL\b", spec) and not re.search(r"\bDEFAULT\b|\bGENERATED\b", spec):
                    out.append(("table (a required column with no default added to it)", table.group(1), s))
        drop = re.match(r"(?i)DROP TABLE (?:IF EXISTS )?(.+?)(?: CASCADE| RESTRICT)?$", s)
        if drop:
            for name in drop.group(1).split(","):
                m = re.fullmatch(IDENT, name.strip())
                if m:
                    out.append(("table", m.group(1), s))
    return out


def allowed(source):
    return {m.group(1) for m in re.finditer(r"--\s*contract:\s*" + IDENT, source)}


def run(*args):
    return subprocess.run(args, check=True, capture_output=True, text=True).stdout


def still_read(base, name):
    """Whether app/src at `base` names `name` as a whole word."""
    found = subprocess.run(["git", "grep", "-q", "-w", "-e", name, base, "--", CODE], capture_output=True)
    return found.returncode == 0


def main(base):
    added = [
        line.split("\t", 1)[1]
        for line in run("git", "diff", "--name-status", "--diff-filter=A", f"{base}...HEAD", "--", MIGRATIONS).splitlines()
        if line.endswith(".rs")
    ]
    problems = []
    for path in added:
        source = open(path).read()
        ok = allowed(source)
        for kind, name, statement in removed_names(sql_of(source)):
            if name in ok or not still_read(base, name):
                continue
            problems.append(f"{path}: drops or changes {kind} `{name}`, which {CODE} still reads at {base[:12]}:\n    {statement}")
    if problems:
        print("\n".join(problems), file=sys.stderr)
        print(
            "\nMigrations run before the rollout, so the release serving must still work afterwards. Add the new\n"
            "column and copy the data now, stop reading the old one in this change, and drop it in a later change\n"
            "(once main's code doesn't name it). If the old code uses the name for something else, add\n"
            "`-- contract: <name>: <why>` to the migration.",
            file=sys.stderr,
        )
        return 1
    print(f"{len(added)} new migration(s); none drops or changes anything the release serving reads.")
    return 0


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1]))
