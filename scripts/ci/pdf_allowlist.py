#!/usr/bin/env python3
"""Refuse any PDF in the repository that isn't on .pdf-allowlist, with the same bytes (sc-10019).

The repository is public, so every PDF in it is published: each one is listed with its SHA-256 and where it comes from
once someone has checked it is synthetic or a free blank template. Checks the files in git's index, which is what the
next commit holds (the pre-commit hook) and, in a fresh checkout, the commit itself (CI's security job). With
`--commits <base>`, CI also checks every file added or changed in each commit of base..HEAD, so a PDF a pull request
adds and deletes again (still published in its history) is caught too. A file counts as a PDF when its name ends in
.pdf (any case) or a line in its first 1024 bytes starts with a PDF header (`%PDF-`), whatever its name or encoding.
Also fails on an entry whose file is gone, so the list stays true.

Usage: python3 scripts/ci/pdf_allowlist.py [--commits <base>]   (from anywhere in the repository)
"""

import hashlib
import subprocess
import sys
from pathlib import Path

ALLOWLIST = ".pdf-allowlist"


def is_pdf(path: str, data: bytes) -> bool:
    if path.lower().endswith(".pdf"):
        return True
    head = data[:1024]
    return head.startswith(b"%PDF-") or b"\n%PDF-" in head or b"\r%PDF-" in head


def parse_allowlist(text: str) -> tuple[dict[str, str], list[str]]:
    """The allow-list's path -> SHA-256, and its malformed lines."""
    entries, problems = {}, []
    for n, line in enumerate(text.splitlines(), start=1):
        if not line.strip() or line.startswith("#"):
            continue
        fields = line.split("\t")
        if len(fields) != 3 or len(fields[1]) != 64 or not fields[2].strip():
            problems.append(f"{ALLOWLIST}:{n}: expected path<TAB>sha256<TAB>provenance: {line!r}")
            continue
        entries[fields[0]] = fields[1].lower()
    return entries, problems


def check(files: dict[str, bytes], allowlist: str) -> list[str]:
    """Problems with these files (path -> bytes) against the allow-list's text."""
    entries, problems = parse_allowlist(allowlist)
    for path, data in sorted(files.items()):
        if not is_pdf(path, data):
            continue
        digest = hashlib.sha256(data).hexdigest()
        if path not in entries:
            problems.append(
                f"{path}: a PDF not on {ALLOWLIST}. The repository is public: commit only synthetic PDFs or checked blank "
                f"templates, never a customer's document, and add it as: {path}\\t{digest}\\t<where it comes from>"
            )
        elif entries[path] != digest:
            problems.append(f"{path}: its bytes changed (SHA-256 {digest}); check it again and update {ALLOWLIST}")
    for path in sorted(set(entries) - set(files)):
        problems.append(f"{ALLOWLIST}: {path} isn't in the repository; remove its line")
    return problems


def read_blobs(shas: list[bytes]) -> list[bytes]:
    """The contents of these blobs, in order."""
    out = subprocess.run(
        ["git", "cat-file", "--batch"], input=b"".join(sha + b"\n" for sha in shas), capture_output=True, check=True
    ).stdout
    blobs, at = [], 0
    for _ in shas:
        header_end = out.index(b"\n", at)
        size = int(out[at:header_end].split(b" ")[2])
        blobs.append(out[header_end + 1 : header_end + 1 + size])
        at = header_end + 1 + size + 1
    return blobs


def index_files() -> dict[str, bytes]:
    """Every regular file in git's index, by path."""
    listing = subprocess.run(["git", "ls-files", "--stage", "-z"], capture_output=True, check=True).stdout
    entries = []
    for entry in filter(None, listing.split(b"\0")):
        meta, path = entry.split(b"\t", 1)
        mode, sha, _stage = meta.split(b" ")
        if mode.startswith(b"100"):
            entries.append((path.decode("utf-8", "surrogateescape"), sha))
    return dict(zip((p for p, _ in entries), read_blobs([sha for _, sha in entries])))


def commit_files(base: str) -> list[tuple[str, str, bytes]]:
    """(commit, path, bytes) for every regular file added or changed in each commit of base..HEAD."""
    commits = subprocess.run(
        ["git", "rev-list", "--reverse", f"{base}..HEAD"], capture_output=True, text=True, check=True
    ).stdout.split()
    changes = []
    for commit in commits:
        raw = subprocess.run(
            ["git", "diff-tree", "-r", "--root", "--no-commit-id", "--no-renames", "--diff-filter=AMT", "-z", commit],
            capture_output=True,
            check=True,
        ).stdout
        fields = raw.split(b"\0")
        for meta, path in zip(fields[0::2], fields[1::2]):
            if not meta:
                continue
            _old_mode, new_mode, _old_sha, new_sha, _status = meta.lstrip(b":").split(b" ")
            if new_mode.startswith(b"100"):
                changes.append((commit, path.decode("utf-8", "surrogateescape"), new_sha))
    blobs = read_blobs([sha for _, _, sha in changes])
    return [(commit, path, data) for (commit, path, _), data in zip(changes, blobs)]


def check_commits(changes: list[tuple[str, str, bytes]], allowlist: str) -> list[str]:
    """Problems with PDFs added or changed in these commits: each version must be on the allow-list as it is now."""
    entries, _ = parse_allowlist(allowlist)
    problems = []
    for commit, path, data in changes:
        if not is_pdf(path, data):
            continue
        digest = hashlib.sha256(data).hexdigest()
        if entries.get(path) != digest:
            problems.append(
                f"{commit[:12]}: {path} (SHA-256 {digest}) is a PDF not on {ALLOWLIST} with these bytes. It stays "
                "public in the pull request's history even if a later commit deletes it: rewrite the branch without it"
            )
    return problems


def main() -> int:
    root = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True)
    root = Path(root.stdout.strip())
    files = index_files()
    allowlist = files.get(ALLOWLIST)
    if allowlist is None:
        allowlist = (root / ALLOWLIST).read_bytes() if (root / ALLOWLIST).exists() else b""
    allowlist = allowlist.decode("utf-8")
    problems = check(files, allowlist)
    if len(sys.argv) == 3 and sys.argv[1] == "--commits":
        problems += check_commits(commit_files(sys.argv[2]), allowlist)
    elif len(sys.argv) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    for problem in problems:
        print(problem, file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
