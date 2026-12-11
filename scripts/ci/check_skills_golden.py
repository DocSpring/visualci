#!/usr/bin/env python3
"""The MCP server's skill list (`get_skill` with no name) against its golden, without a Rust build.

app/src/skills.rs lists every plugin/skills/<name>/SKILL.md by name with its front matter's `description:` (a JSON
string), and the golden app/tests/golden/mcp/get_skill_lists_the_skills_and_returns_one/get_skill.json records that
answer. A skill renamed, added or redescribed changes it, and only Rust CI caught it (#763, 11 Dec 2026): ci:quick
builds no Rust, so this compares the two directly. `--fix` writes the skills into the golden (its text and
structuredContent, as serde_json writes them), for the diff to review.
"""

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GOLDEN = ROOT / "app/tests/golden/mcp/get_skill_lists_the_skills_and_returns_one/get_skill.json"
UPDATE = "scripts/ci/check_skills_golden.py --fix"


def description(text: str) -> str:
    """As skills.rs: the first `description: ` line's JSON string, or empty."""
    for line in text.splitlines():
        if line.startswith("description: "):
            try:
                value = json.loads(line.removeprefix("description: "))
            except json.JSONDecodeError:
                return ""
            return value if isinstance(value, str) else ""
    return ""


def skills(root: Path) -> list[dict]:
    found = []
    for skill in sorted((root / "plugin/skills").iterdir()):
        md = skill / "SKILL.md"
        if skill.is_dir() and md.is_file():
            found.append({"name": skill.name, "description": description(md.read_text())})
    return sorted(found, key=lambda s: s["name"])


def recorded(golden: Path) -> list[dict]:
    answer = json.loads(golden.read_text())
    return json.loads(answer["result"]["content"][0]["text"])["skills"]


def text(skills_list: list[dict]) -> str:
    """The tool's text answer as serde_json writes it: compact, keys sorted, non-ASCII as is."""
    return json.dumps({"skills": skills_list}, separators=(",", ":"), ensure_ascii=False, sort_keys=True)


def fix(golden: Path, skills_list: list[dict]) -> None:
    answer = json.loads(golden.read_text())
    answer["result"]["content"][0]["text"] = text(skills_list)
    answer["result"]["structuredContent"] = json.loads(text(skills_list))
    golden.write_text(json.dumps(answer, indent=2, ensure_ascii=False) + "\n")


def differences(have: list[dict], golden: list[dict]) -> list[str]:
    ours, theirs = ({s["name"]: s["description"] for s in x} for x in (have, golden))
    lines = [f"  {n}: a skill, not in the golden" for n in sorted(ours.keys() - theirs.keys())]
    lines += [f"  {n}: in the golden, no longer a skill" for n in sorted(theirs.keys() - ours.keys())]
    lines += [f"  {n}: its description changed" for n in sorted(ours.keys() & theirs.keys()) if ours[n] != theirs[n]]
    return lines


def main() -> int:
    have = skills(ROOT)
    if sys.argv[1:] == ["--fix"]:
        fix(GOLDEN, have)
        return 0
    lines = differences(have, recorded(GOLDEN))
    if not lines:
        return 0
    print(f"{GOLDEN.relative_to(ROOT)} doesn't list the skills plugin/skills has:", file=sys.stderr)
    print("\n".join(lines), file=sys.stderr)
    print(f"Update it: {UPDATE}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
