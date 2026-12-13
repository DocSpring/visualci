#!/usr/bin/env python3
"""The docs and skills name only versions and packages that exist: a CLI version no newer than the workspace's
(Cargo.toml), and an @visualci-com package that one of the repo's package.json files names, at no newer version than
it has. On 11 Dec 2026 the docs said a feature needed CLI 0.2.85 before it shipped, and #763's docs named npm packages
before they were published.

    scripts/ci/check_doc_versions.py      frontend/content and plugin/skills, as git tracks them

Tests: scripts/ci/test_check_doc_versions.py.
"""
import json
import re
import subprocess
import sys
import tomllib

ROOTS = ["frontend/content", "plugin/skills"]
VERSION = r"v?(\d+\.\d+\.\d+)"
# `CLI 0.2.88`, and `version 0.2.46` on a line about the CLI
CLI = re.compile(r"\bCLI\s+" + VERSION)
CLI_LINE = re.compile(r"\bCLI\b")
LATER_VERSION = re.compile(r"\bversion\s+" + VERSION)
PACKAGE = re.compile(r"@visualci-com/([a-z0-9][a-z0-9-]*)(?:@" + VERSION + r")?")


def parse(version):
    return tuple(int(part) for part in version.split("."))


def problems(path, text, cli, packages):
    """Each problem in one file's text, as `path:line: message`."""
    for number, line in enumerate(text.splitlines(), 1):
        named = [m.group(1) for m in CLI.finditer(line)]
        if CLI_LINE.search(line):
            named += [m.group(1) for m in LATER_VERSION.finditer(line)]
        for version in named:
            if parse(version) > parse(cli):
                yield f"{path}:{number}: names CLI {version}, newer than the workspace's {cli} (Cargo.toml)"
        for m in PACKAGE.finditer(line):
            name, version = f"@visualci-com/{m.group(1)}", m.group(2)
            if name not in packages:
                yield f"{path}:{number}: names {name}, which no package.json in the repo is"
            elif version and parse(version) > parse(packages[name]):
                yield f"{path}:{number}: names {name}@{version}, newer than its package.json's {packages[name]}"


def published_packages():
    """Each public @visualci-com package's name and version, from the repo's package.json files."""
    out = {}
    for path in subprocess.check_output(["git", "ls-files", "*package.json"], text=True).split():
        with open(path) as f:
            data = json.load(f)
        name = data.get("name", "")
        if name.startswith("@visualci-com/") and not data.get("private") and "version" in data:
            out[name] = data["version"]
    return out


def main():
    with open("Cargo.toml", "rb") as f:
        cli = tomllib.load(f)["workspace"]["package"]["version"]
    packages = published_packages()
    found = []
    for path in subprocess.check_output(["git", "ls-files", "--", *ROOTS], text=True).split():
        if path.endswith((".md", ".mdx", ".txt", ".json")):
            with open(path) as f:
                found += problems(path, f.read(), cli, packages)
    for problem in found:
        print(problem)
    if found:
        sys.exit(1)
    print(f"Docs and skills name CLI versions up to {cli} and only the repo's {len(packages)} packages")


if __name__ == "__main__":
    main()
