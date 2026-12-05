#!/usr/bin/env python3
"""Refuse any PDF in the repository that isn't on .pdf-allowlist, with the same bytes (sc-10019).

The repository is public, so every PDF in it is published: each one is listed with its SHA-256 and where it comes from
once someone has checked it is synthetic or a free blank template. Checks the files in git's index, which is what the
next commit holds (the pre-commit hook) and, in a fresh checkout, the commit itself (CI's security job). A file counts as
a PDF when its name ends in .pdf (any case) or it is binary with a PDF header in its first 1024 bytes, whatever its name.
Also fails on an entry whose file is gone, so the list stays true.

Usage: python3 scripts/ci/pdf_allowlist.py   (from anywhere in the repository)
"""

import hashlib
import subprocess
import sys
from pathlib import Path

ALLOWLIST = ".pdf-allowlist"


def is_pdf(path: str, data: bytes) -> bool:
    if path.lower().endswith(".pdf"):
        return True
    if b"%PDF-" not in data[:1024]:
        return False
    try:
        data.decode("utf-8")
    except UnicodeDecodeError:
        return True
    return False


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


def index_files() -> dict[str, bytes]:
    """Every regular file in git's index, by path."""
    listing = subprocess.run(["git", "ls-files", "--stage", "-z"], capture_output=True, check=True).stdout
    blobs = []
    for entry in filter(None, listing.split(b"\0")):
        meta, path = entry.split(b"\t", 1)
        mode, sha, _stage = meta.split(b" ")
        if mode.startswith(b"100"):
            blobs.append((path.decode("utf-8", "surrogateescape"), sha))
    out = subprocess.run(
        ["git", "cat-file", "--batch"], input=b"".join(sha + b"\n" for _, sha in blobs), capture_output=True, check=True
    ).stdout
    files, at = {}, 0
    for path, _ in blobs:
        header_end = out.index(b"\n", at)
        size = int(out[at:header_end].split(b" ")[2])
        files[path] = out[header_end + 1 : header_end + 1 + size]
        at = header_end + 1 + size + 1
    return files


def main() -> int:
    root = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True)
    root = Path(root.stdout.strip())
    files = index_files()
    allowlist = files.get(ALLOWLIST)
    if allowlist is None:
        allowlist = (root / ALLOWLIST).read_bytes() if (root / ALLOWLIST).exists() else b""
    problems = check(files, allowlist.decode("utf-8"))
    for problem in problems:
        print(problem, file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
