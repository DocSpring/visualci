#!/usr/bin/env python3
"""Rewrite the visualci kustomization's commit line and image digests: set_digests.py <file> <commit> <app> <renderer>.

The app is visualci-app, the Laravel Rust app in app/ (since the sc-8900 cutover)."""
import re
import sys

path, commit, app, renderer = sys.argv[1:5]
for d in (app, renderer):
    if not d.startswith("sha256:"):
        sys.exit(f"not a digest: {d!r}")
text = open(path).read()
text = re.sub(r"^# visualci commit: [0-9a-f]{40}$", f"# visualci commit: {commit}", text, flags=re.M)
for name, digest in (("visualci-app", app), ("visualci-renderer", renderer)):
    text, n = re.subn(
        rf"(- name: ghcr\.io/docspring/{name}\n\s+digest: )sha256:[0-9a-f]+", rf"\g<1>{digest}", text
    )
    if n != 1:
        sys.exit(f"{path}: no digest line for {name}")
open(path, "w").write(text)
