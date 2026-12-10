#!/usr/bin/env python3
"""The words people read in VisualCI stay plain and short (sc-11139).

Nathan, 1 Dec 2026: "ai always adds way too much text to uis. hide anything like this in a tooltip (?)". Each phrase
he objected to got fixed where he saw it, and nothing stopped the next one. This check reads the copy people see:

- the app's and the site's text in frontend/src (JSX text and string literals that read as prose, not comments or
  class names);
- text a coding agent reads (frontend/src/lib/agentPrompts.ts: the setup prompt), held to the paragraph budget, not the
  app's, since each of its steps is one complete instruction;
- the Markdown in frontend/content (docs, pages, blog posts and changelog entries), outside code, tables and front
  matter keys other than title and description;
- the server's words (SERVER below): the MCP server's instructions, tool descriptions and answers, the emails, and
  the pull request comment and check text. Rust string literals that read as prose (not comments, tests, SQL or log
  lines), and the /// docs inside a #[derive(JsonSchema)] type, which become the argument descriptions.

It fails on two things:

1. A banned phrase (BANNED below): words Nathan has struck out, and the writing habits that mark text as AI-written.
   Say what happens instead.
2. Text over its length budget: an app string over 25 words (put the rest in a <Help> tooltip, or cut it), or a Markdown
   paragraph or server string over 90 words (split it, or make it a list). Files that were already over when this check
   arrived are listed in scripts/ci/copy_lengths.txt with how many long passages each has. That number only goes down:
   the check fails when a file gains one. When a file has fewer than its line says, lower the line (or delete it at
   0). Given files, the check fails until it's done; over every file (CI) it's a notice, since two pull requests that
   each cut one can pass alone and meet in the merge queue.

A phrase that's right where it is (a quote, the name of the thing) goes in scripts/ci/copy_exceptions.txt as
`<path> <phrase> -- <why>`, the way suppressions.txt works.

  scripts/ci/check_copy.py [<file>...]   (no files: every file git tracks or would add (uncommitted ones too), that it reads)
  scripts/ci/check_copy.py --list        (print every long passage, longest first)
"""

import os
import re
import subprocess
import sys

EXCEPTIONS = "scripts/ci/copy_exceptions.txt"
LENGTHS = "scripts/ci/copy_lengths.txt"
APP_WORDS = 25
PARAGRAPH_WORDS = 90

# Each entry: (pattern, what to do instead). Case-insensitive, matched on word boundaries.
BANNED = [
    (r"the hard part", "name the thing, or say what happens (Nathan, 6 Dec 2026: a significant AI tell)"),
    (r"the part (?:that|worth|where)", "name the thing"),
    (r"carried forward", "say what happens to them, such as \"keep their last result\""),
    (r"kept with", "say what happens (Nathan, 2 Dec 2026: \"'kept with the review' is not good wording\")"),
    (r"checked by group", "say what VisualCI compares"),
    (r"(?:is|are|was|were)n'?t (?:just|merely|only)\b", "state the point directly: drop the \"not X\" half"),
    (r"not (?:just|merely) (?:a|an|the|about)\b", "state the point directly: drop the \"not X\" half"),
    (r"it'?s not \w+(?: \w+)?, it'?s", "state the point directly: drop the \"not X\" half"),
    (r"let'?s (?:dive|explore|break)", "start with the point"),
    (r"here'?s the thing", "start with the point"),
    (r"in today'?s (?:fast|world|landscape)", "start with the reader's problem"),
    (r"delve|deep dive", "say what the section covers"),
    (r"seamless(?:ly)?", "say what the reader no longer has to do"),
    (r"leverag(?:e|es|ing)", "use"),
    (r"unlock(?:s|ing)? the", "say what the reader can do"),
    (r"game[- ]changer|next level|best[- ]in[- ]class|world[- ]class|cutting[- ]edge|supercharge", "give the fact"),
    (r"testament to|pivotal", "give the fact"),
    (r"effortless(?:ly)?", "give the number of steps"),
    (r"\w ?— ?\w|\w -- \w", "a comma, colon, period or parentheses in place of the dash"),
]
BANNED_RE = [(re.compile(rf"\b{p}" if p[0].isalpha() else p, re.I), p, fix) for p, fix in BANNED]

APP = re.compile(r"^frontend/src/.*\.tsx?$")
APP_SKIP = re.compile(r"(^|/)__tests__/|\.test\.tsx?$|^frontend/src/bindings/|\.d\.ts$")
# Text a coding agent reads (the setup prompt): complete instructions, held to the paragraph budget like the server's words
AGENT_TEXT = re.compile(r"^frontend/src/lib/agentPrompts\.ts$")
CONTENT = re.compile(r"^frontend/content/.*\.md$")
SERVER = re.compile(
    r"^(app/src/(mcp/[^/]+|notify/[^/]+|forge/(pr_comment[^/]*|checks|report))|crates/visualci-report/src/comment)\.rs$"
)
SERVER_SKIP = re.compile(r"_tests?\.rs$")
LOG_CALL = re.compile(r"\b(?:trace|debug|info|warn|error|panic|expect|unreachable|assert\w*)!?\(\s*$")
SQL = re.compile(r"\b(?:SELECT|INSERT|UPDATE|DELETE|WHERE|JOIN|RETURNING)\b")


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def listed():
    """The files git tracks, and the uncommitted ones it would add (not ignored ones): a run before the commit checks
    what the commit will have."""
    out = subprocess.check_output(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"], text=True)
    return [p for p in out.split("\0") if p]


def words(text):
    return len(re.findall(r"[A-Za-z0-9][\w'’.-]*", text))


def strip_comments(src):
    """TypeScript without its comments, with string literals left in place (a // inside a string isn't a comment)."""
    out = []
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        if c in "'\"`":
            j = i + 1
            while j < n and src[j] != c:
                j += 2 if src[j] == "\\" else 1
            out.append(src[i : j + 1])
            i = j + 1
        elif src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
        elif src.startswith("/*", i):
            j = src.find("*/", i + 2)
            out.append("\n" * src.count("\n", i, n if j < 0 else j))
            i = n if j < 0 else j + 2
        else:
            out.append(c)
            i += 1
    return "".join(out)


PROSE = re.compile(r"[A-Za-z]{2,}[^\n]* [^\n]*[A-Za-z]{2,}")
CLASSY = re.compile(r"^[a-z0-9 _:/\[\]().%#-]+$")  # class names, CSS values, keys: no capitals or sentence punctuation
SVG_PATH = re.compile(r"^[MmLlHhVvCcSsQqTtAaZz0-9 .,-]+$")  # an icon's path data
JSX_TEXT = re.compile(r">((?:[^<>{}]|\{[^{}]*\})*)<")


def app_copy(path):
    """(line, text) for each piece of visible text in a .tsx/.ts file."""
    src = strip_comments(read(path))
    found = []
    for m in re.finditer(r"'((?:[^'\\\n]|\\.)*)'|\"((?:[^\"\\\n]|\\.)*)\"|`((?:[^`\\]|\\.)*)`", src):
        text = next(g for g in m.groups() if g is not None)
        text = re.sub(r"\$\{[^}]*\}", "X", text)
        if PROSE.search(text) and not CLASSY.match(text) and not SVG_PATH.match(text) and not re.search(r"[{};=]|=>|\bfunction\b", text):
            found.append((src.count("\n", 0, m.start()) + 1, text))
    if path.endswith(".tsx"):
        for m in JSX_TEXT.finditer(src):
            text = re.sub(r"\{[^{}]*\}", "X", m.group(1))
            text = " ".join(text.split())
            if PROSE.search(text) and not re.search(r"[;=]|&&|\|\||=>|\breturn\b|\bconst\b", text):
                found.append((src.count("\n", 0, m.start()) + 1, text))
    return found


def rust_strings(src):
    """(line, text, the code before it on its line) for each string literal in Rust source, outside comments."""
    found = []
    i, n = 0, len(src)
    while i < n:
        if src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
            continue
        if src.startswith("/*", i):
            j = src.find("*/", i + 2)
            i = n if j < 0 else j + 2
            continue
        raw = re.match(r'b?r(#*)"', src[i:]) if i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_") else None
        if raw:
            end = '"' + raw.group(1)
            j = src.find(end, i + raw.end())
            j = n if j < 0 else j
            text, nxt = src[i + raw.end() : j], j + len(end)
        elif src[i] == '"':
            j = i + 1
            while j < n and src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            text, nxt = src[i + 1 : j], j + 1
            text = re.sub(r"\\\n\s*", " ", text).replace('\\"', '"').replace("\\n", " ")
        elif src[i] == "'":
            char = re.match(r"'(?:\\.|[^\\'])'", src[i:])
            i += char.end() if char else 1
            continue
        else:
            i += 1
            continue
        line_start = src.rfind("\n", 0, i) + 1
        found.append((src.count("\n", 0, i) + 1, text, src[line_start:i]))
        i = nxt
    return found


def schema_docs(src):
    """(line, text) for each /// block inside a #[derive(JsonSchema)] type: the argument descriptions agents read."""
    found = []
    for derive in re.finditer(r"#\[derive\([^)]*JsonSchema[^)]*\)\]", src):
        open_at = src.find("{", derive.end())
        depth, end = 0, open_at
        while end < len(src):
            depth += {"{": 1, "}": -1}.get(src[end], 0)
            if depth == 0:
                break
            end += 1
        first = src.count("\n", 0, open_at) + 1
        block, start = [], 0
        for number, line in enumerate(src[open_at:end].split("\n"), first):
            doc = re.match(r"\s*///\s?(.*)", line)
            if doc:
                start = start or number
                block.append(doc.group(1))
            elif block:
                found.append((start, " ".join(" ".join(block).split())))
                block, start = [], 0
    return found


def server_copy(path):
    """(line, text) for each prose string in a server file, before its tests."""
    src = read(path)
    tests = re.search(r"^#\[cfg\(test\)\]", src, re.M)
    if tests:
        src = src[: tests.start()]
    found = [(line, text) for line, text in schema_docs(src) if PROSE.search(text)]
    for line, text, before in rust_strings(src):
        text = " ".join(re.sub(r"\{[^{}]*\}", "X", re.sub(r"<[^>]+>", " ", text)).split())
        if LOG_CALL.search(before) or SQL.search(text):
            continue
        if PROSE.search(text) and not CLASSY.match(text) and not SVG_PATH.match(text):
            found.append((line, text))
    return found


def content_copy(path):
    """(line, text) for each paragraph, list item, heading and title or description in a Markdown file."""
    lines = read(path).split("\n")
    found, block, start = [], [], 0
    fence, front = False, lines[:1] == ["---"]

    def flush():
        if block:
            text = " ".join(block)
            text = re.sub(r"`[^`]*`", "X", text)
            text = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", text)
            text = re.sub(r"<[^>]+>|https?://\S+", " ", text)
            found.append((start, text.strip()))
            block.clear()

    for i, line in enumerate(lines, 1):
        s = line.strip()
        if front:
            if i > 1 and s == "---":
                front = False
            elif re.match(r"(title|description):", s):
                found.append((i, s.split(":", 1)[1].strip().strip("'\"")))
            continue
        if s.startswith(("```", "~~~")):
            flush()
            fence = not fence
            continue
        if fence or s.startswith("|") or s.startswith("    ") and not block:
            flush()
            continue
        if not s:
            flush()
            continue
        if re.match(r"(#+ |[-*+] |\d+[.)] |> )", s):
            flush()
            start = i
            block.append(re.sub(r"^(#+|[-*+]|\d+[.)]|>)\s+", "", s))
            continue
        if not block:
            start = i
        block.append(s)
    flush()
    return found


def load_exceptions():
    allowed = set()
    for line in read(EXCEPTIONS).split("\n"):
        line = line.split("#", 1)[0] if line.lstrip().startswith("#") else line
        if " -- " not in line:
            continue
        path, phrase = line.rsplit(" -- ", 1)[0].strip().split(" ", 1)
        allowed.add((path, phrase.strip().lower()))
    return allowed


def load_lengths():
    caps = {}
    for line in read(LENGTHS).split("\n"):
        line = line.split("#", 1)[0].strip()
        if line:
            path, count = line.rsplit(None, 1)
            caps[path] = int(count)
    return caps


def scan(path):
    """(problems, long passages) for one file."""
    if AGENT_TEXT.match(path):
        pieces, budget = app_copy(path), PARAGRAPH_WORDS
    elif APP.match(path) and not APP_SKIP.search(path):
        pieces, budget = app_copy(path), APP_WORDS
    elif CONTENT.match(path):
        pieces, budget = content_copy(path), PARAGRAPH_WORDS
    elif SERVER.match(path) and not SERVER_SKIP.search(path):
        pieces, budget = server_copy(path), PARAGRAPH_WORDS
    else:
        return None
    phrases, long = [], []
    for line, text in pieces:
        for rx, pattern, fix in BANNED_RE:
            m = rx.search(text)
            if m:
                phrases.append((line, m.group(0), fix))
        n = words(text)
        if n > budget:
            long.append((line, n, budget, text))
    return phrases, long


def main(args):
    os.chdir(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
    listing = "--list" in args
    args = [a for a in args if a != "--list"]
    tracked = listed()
    paths = args or tracked
    allowed, caps = load_exceptions(), load_lengths()
    failed, everything, used, notices = [], [], set(), []
    # Lowering a file's count fails only for the files named; over every file it's a notice
    lower = failed if args else notices
    read_files = 0
    for path in paths:
        if not os.path.isfile(path):
            continue
        result = scan(path)
        if result is None:
            continue
        read_files += 1
        phrases, long = result
        for line, phrase, fix in phrases:
            if (path, phrase.lower()) in allowed:
                used.add((path, phrase.lower()))
                continue
            failed.append(f"{path}:{line}: \"{phrase}\": {fix}.")
        everything += [(n, budget, path, line, text) for line, n, budget, text in long]
        cap = caps.get(path, 0)
        if len(long) > cap:
            for line, n, budget, _ in long:
                failed.append(f"{path}:{line}: {n} words, over the budget of {budget}: cut it, split it, or move the detail into a tooltip.")
            if cap:
                failed.append(f"{path}: {len(long)} passages over budget, more than the {cap} in {LENGTHS}.")
        elif path in caps and len(long) < cap:
            word = "delete its line" if not long else f"lower it to {len(long)}"
            lower.append(f"{path}: {len(long)} passages over budget, fewer than the {cap} in {LENGTHS}: {word}.")
    if not args:
        for path, phrase in sorted(allowed - used):
            failed.append(f"{EXCEPTIONS}: \"{path} {phrase}\" no longer matches anything: delete its line.")
        for path in sorted(caps):
            if not os.path.isfile(path):
                failed.append(f"{LENGTHS}: {path} doesn't exist: delete its line (or move it to the file's new path).")
    if listing:
        for n, budget, path, line, text in sorted(everything, reverse=True):
            print(f"{n:4d}/{budget} {path}:{line}: {text[:110]}")
        return 0
    for n in notices:
        print(f"notice: {n}")
    for f in failed:
        print(f)
    if failed:
        print(f"\n{len(failed)} problem(s). The rules are at the top of scripts/ci/check_copy.py.")
        return 1
    print(f"Copy: {read_files} files read, {len(caps)} with their own count of long passages in {LENGTHS}.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
