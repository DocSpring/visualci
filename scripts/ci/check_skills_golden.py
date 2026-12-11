#!/usr/bin/env python3
"""The MCP server's skill list (`get_skill` with no name) against its golden, without a Rust build.

app/src/skills.rs lists every plugin/skills/<name>/SKILL.md by name with its front matter's `description:` (a JSON
string), and the golden app/tests/golden/mcp/get_skill_lists_the_skills_and_returns_one/get_skill.json records that
answer. A skill renamed, added or redescribed changes it, and only Rust CI caught it (#763, 11 Dec 2026): ci:quick
builds no Rust, so this compares the two directly, and the same test's get_skill-2.json, one skill's SKILL.md word
for word. `--fix` writes them (the list as serde_json writes it), for the diff to review.

Not covered: a description with text the goldens replace by a placeholder (a token, a time, an id: golden/mod.rs's
`normalize`) would need that replacement too. None has one.
"""

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GOLDEN = ROOT / "app/tests/golden/mcp/get_skill_lists_the_skills_and_returns_one/get_skill.json"
ONE = GOLDEN.with_name("get_skill-2.json")
UPDATE = "scripts/ci/check_skills_golden.py --fix"


def description(text: str) -> str:
    """As skills.rs: the first `description: ` line's JSON string, or empty."""
    # Rust's `lines()`: split on \n alone, dropping a \r before it (splitlines() also splits on U+2028 and others)
    for line in (raw.removesuffix("\r") for raw in text.split("\n")):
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
            found.append({"name": skill.name, "description": description(md.read_text(encoding="utf-8"))})
    return sorted(found, key=lambda s: s["name"])


def answer(golden: Path) -> dict:
    return json.loads(golden.read_text(encoding="utf-8"))


def recorded(golden: Path) -> list[dict]:
    return json.loads(answer(golden)["result"]["content"][0]["text"])["skills"]


def text(skills_list: list[dict]) -> str:
    """The tool's text answer as serde_json writes it: compact, keys sorted, non-ASCII as is."""
    return json.dumps({"skills": skills_list}, separators=(",", ":"), ensure_ascii=False, sort_keys=True)


def write(golden: Path, value: dict) -> None:
    golden.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def fix(golden: Path, skills_list: list[dict]) -> None:
    value = answer(golden)
    value["result"]["content"][0]["text"] = text(skills_list)
    value["result"]["structuredContent"] = json.loads(text(skills_list))
    write(golden, value)


def skill_md(root: Path, one: Path) -> tuple[str, str]:
    """The skill get_skill-2.json asks for, and its SKILL.md now."""
    name = answer(one)["arguments"]["name"]
    return name, (root / "plugin/skills" / name / "SKILL.md").read_text(encoding="utf-8")


def fix_one(root: Path, one: Path) -> None:
    value = answer(one)
    value["result"]["content"][0]["text"] = skill_md(root, one)[1]
    write(one, value)


def one_differs(root: Path, one: Path) -> list[str]:
    name, md = skill_md(root, one)
    return [] if answer(one)["result"]["content"][0]["text"] == md else [f"  {name}: its SKILL.md changed ({one.name})"]


def differences(have: list[dict], golden: list[dict], structured: dict | None = None) -> list[str]:
    ours, theirs = ({s["name"]: s["description"] for s in x} for x in (have, golden))
    lines = [f"  {n}: a skill, not in the golden" for n in sorted(ours.keys() - theirs.keys())]
    lines += [f"  {n}: in the golden, no longer a skill" for n in sorted(theirs.keys() - ours.keys())]
    lines += [f"  {n}: its description changed" for n in sorted(ours.keys() & theirs.keys()) if ours[n] != theirs[n]]
    if not lines and have != golden:
        lines.append("  the golden lists them in another order (get_skill sorts them by name)")
    if structured is not None and structured != {"skills": golden}:
        lines.append("  its structuredContent isn't its text's list")
    return lines


def main() -> int:
    if sys.argv[1:] not in ([], ["--fix"]):
        print(f"usage: {UPDATE.split()[0]} [--fix]", file=sys.stderr)
        return 2
    have = skills(ROOT)
    if sys.argv[1:] == ["--fix"]:
        fix(GOLDEN, have)
        fix_one(ROOT, ONE)
        return 0
    lines = differences(have, recorded(GOLDEN), answer(GOLDEN)["result"]["structuredContent"]) + one_differs(ROOT, ONE)
    if not lines:
        return 0
    print(f"{GOLDEN.parent.relative_to(ROOT)}/ doesn't match plugin/skills:", file=sys.stderr)
    print("\n".join(lines), file=sys.stderr)
    print(f"Update it: {UPDATE}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
