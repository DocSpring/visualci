#!/usr/bin/env python3
"""The docs and skills name only versions and packages that exist. A CLI version must be no newer than the workspace's
(Cargo.toml), which main releases on merge. An @visualci-com package, and a version pinned with it, must be on npm,
unless this change bumps that package's package.json to it (the release publishes it on merge). On 11 Dec 2026 the
docs said a feature needed CLI 0.2.85 before it shipped, and #763's docs named npm packages that had package.json files
but weren't published yet.

    scripts/ci/check_doc_versions.py [<base commit>]   frontend/content and plugin/skills, as git tracks them

It asks the npm registry about each package named, and fails when the registry can't be reached.

Tests: scripts/ci/test_check_doc_versions.py.
"""
import json
import re
import subprocess
import sys
import tomllib
import urllib.error
import urllib.parse
import urllib.request

ROOTS = ["frontend/content", "plugin/skills"]
VERSION = r"v?(\d+\.\d+\.\d+)"
# `CLI 0.2.88`, and `version 0.2.46` on a line about the CLI
CLI = re.compile(r"\bCLI\s+" + VERSION)
CLI_LINE = re.compile(r"\bCLI\b")
LATER_VERSION = re.compile(r"\bversion\s+" + VERSION)
PACKAGE = re.compile(r"@visualci-com/([a-z0-9][a-z0-9-]*)(?:@" + VERSION + r")?")


def parse(version):
    return tuple(int(part) for part in version.split("."))


def problems(path, text, cli, npm):
    """Each problem in one file's text, as `path:line: message`. `npm(name)` gives the versions that package can be
    named at (on npm, or published by this change), or None when it has none."""
    for number, line in enumerate(text.splitlines(), 1):
        named = [m.group(1) for m in CLI.finditer(line)]
        if CLI_LINE.search(line):
            named += [m.group(1) for m in LATER_VERSION.finditer(line)]
        for version in named:
            if parse(version) > parse(cli):
                yield f"{path}:{number}: names CLI {version}, newer than the workspace's {cli} (Cargo.toml)"
        for m in PACKAGE.finditer(line):
            name, version = f"@visualci-com/{m.group(1)}", m.group(2)
            versions = npm(name)
            if versions is None:
                yield f"{path}:{number}: names {name}, which isn't on npm (and this change doesn't publish it)"
            elif version and version not in versions:
                yield f"{path}:{number}: names {name}@{version}, which isn't on npm (and this change doesn't publish it)"


def package_versions(base):
    """Each public @visualci-com package's version that this change sets: its package.json's, when it differs from the
    base's (or the file is new), since the release publishes it on merge."""
    out = {}
    for path in subprocess.check_output(["git", "ls-files", "*package.json"], text=True).split():
        with open(path) as f:
            data = json.load(f)
        name = data.get("name", "")
        if not name.startswith("@visualci-com/") or data.get("private") or "version" not in data:
            continue
        before = None
        if base:
            shown = subprocess.run(["git", "show", f"{base}:{path}"], capture_output=True, text=True)
            if shown.returncode == 0:
                before = json.loads(shown.stdout).get("version")
        if data["version"] != before:
            out[name] = data["version"]
    return out


def registry(name):
    """The versions npm has of a package, or None when npm has no such package. Raises when npm can't be reached."""
    url = "https://registry.npmjs.org/" + urllib.parse.quote(name, safe="@")
    request = urllib.request.Request(url, headers={"Accept": "application/vnd.npm.install-v1+json"})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return set(json.load(response).get("versions", {}))
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return None
        raise


def main():
    with open("Cargo.toml", "rb") as f:
        cli = tomllib.load(f)["workspace"]["package"]["version"]
    bumped = package_versions(sys.argv[1] if len(sys.argv) > 1 else "")
    known = {}

    def npm(name):
        if name not in known:
            try:
                versions = registry(name)
            except (OSError, ValueError) as e:
                sys.exit(f"check_doc_versions: couldn't ask the npm registry about {name}: {e}")
            if name in bumped:
                versions = (versions or set()) | {bumped[name]}
            known[name] = versions
        return known[name]

    found = []
    for path in subprocess.check_output(["git", "ls-files", "--", *ROOTS], text=True).split():
        if path.endswith((".md", ".mdx", ".txt", ".json")):
            with open(path) as f:
                found += problems(path, f.read(), cli, npm)
    for problem in found:
        print(problem)
    if found:
        sys.exit(1)
    print(f"Docs and skills name CLI versions up to {cli}, and {len(known)} npm packages, each on npm")


if __name__ == "__main__":
    main()
