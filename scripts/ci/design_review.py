"""A pull request that changes what people see needs a "Design review:" line in its body (sc-12747).

The line names who reviewed the change (the design reviewer, the coordinator, with the PR's VisualCI build) or why it
needs none: `Design review: craftsman@agents approved build 5861` or `Design review: none needed, only a test id moved`.
DESIGN.md's checklist, item 12, says every visible change is reviewed by someone other than its builder before it
merges; this makes the PR say so.

  python3 scripts/ci/design_review.py <event.json> <changed-files.txt>

The workflow (design-review.yml) runs it when the PR opens, gets a push, or its body is edited, so adding the line
re-runs it without a push. Tests: scripts/ci/test_design_review.py.
"""

import json
import re
import sys

# What a person sees: the frontend's screens, the emails, the MCP server's text, the OAuth page. Tests aren't.
VISIBLE = (
    "frontend/src/",
    "app/src/notify/",
    "app/src/mcp/",
    "app/resources/views/",
)
NOT_VISIBLE = re.compile(r"(^|/)__tests__/|\.test\.[jt]sx?$|(^|/)tests?\.rs$|_tests\.rs$")
LINE = re.compile(r"^[ \t>*_-]*design review[*_]*:[*_]*[ \t]*\S", re.IGNORECASE | re.MULTILINE)


def visible(files):
    return [f for f in files if f.startswith(VISIBLE) and not NOT_VISIBLE.search(f)]


def check(body, files):
    """Returns the error message, or None when the PR passes."""
    shown = visible(files)
    if not shown or LINE.search(body or ""):
        return None
    listed = "\n".join(f"  {f}" for f in shown[:10]) + ("\n  ..." if len(shown) > 10 else "")
    return (
        f"This PR changes what people see ({len(shown)} file{'s' if len(shown) != 1 else ''}):\n{listed}\n"
        "Add a line to its description saying who reviewed the change, or why it needs no review, e.g.\n"
        "  Design review: craftsman@agents approved VisualCI build 5861\n"
        "  Design review: none needed, it only renames a test id\n"
        "Editing the description re-runs this check (DESIGN.md, item 12)."
    )


def main():
    with open(sys.argv[1]) as f:
        event = json.load(f)
    with open(sys.argv[2]) as f:
        files = [line.strip() for line in f if line.strip()]
    error = check(event.get("pull_request", {}).get("body"), files)
    if error:
        print("::error title=Design review::" + error.splitlines()[0])
        print(error)
        sys.exit(1)
    shown = visible(files)
    print(f"{len(shown)} visible file(s) changed" + (", and the description has its Design review line" if shown else ""))


if __name__ == "__main__":
    main()
