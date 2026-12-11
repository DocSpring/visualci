"""scripts/ci/check_skills_golden.py: a skill added, removed or redescribed fails until the golden is updated."""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, os.path.dirname(__file__))
import check_skills_golden  # noqa: E402


class SkillsGolden(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(lambda: __import__("shutil").rmtree(self.root))

    def skill(self, name, description):
        d = self.root / "plugin/skills" / name
        d.mkdir(parents=True)
        (d / "SKILL.md").write_text(f"---\nname: {name}\ndescription: {json.dumps(description)}\n---\n# {name}\n")

    def golden(self, skills):
        text = json.dumps({"skills": skills})
        path = self.root / "golden.json"
        path.write_text(json.dumps({"arguments": {}, "result": {"content": [{"text": text}]}}))
        return check_skills_golden.recorded(path)

    def diff(self, skills):
        return check_skills_golden.differences(check_skills_golden.skills(self.root), self.golden(skills))

    def test_the_same_skills_pass(self):
        self.skill("b", "Bee. Use when")
        self.skill("a", "Ay. Use when")
        self.assertEqual(self.diff([{"name": "a", "description": "Ay. Use when"}, {"name": "b", "description": "Bee. Use when"}]), [])

    def test_a_renamed_skill_fails_both_ways(self):
        self.skill("new", "Same")
        self.assertEqual(
            self.diff([{"name": "old", "description": "Same"}]),
            ["  new: a skill, not in the golden", "  old: in the golden, no longer a skill"],
        )

    def test_a_changed_description_fails(self):
        self.skill("a", "Now")
        self.assertEqual(self.diff([{"name": "a", "description": "Then"}]), ["  a: its description changed"])

    def test_fix_writes_the_skills_and_then_it_passes(self):
        self.skill("a", "Ay — non-ASCII. Use when")
        path = self.root / "golden.json"
        self.golden([{"name": "old", "description": "Then"}])
        check_skills_golden.fix(path, check_skills_golden.skills(self.root))
        have = check_skills_golden.skills(self.root)
        self.assertEqual(check_skills_golden.differences(have, check_skills_golden.recorded(path)), [])
        self.assertIn("Ay — non-ASCII", path.read_text())

    def test_a_missing_or_bad_description_reads_as_empty_like_skills_rs(self):
        self.assertEqual(check_skills_golden.description("name: a\n"), "")
        self.assertEqual(check_skills_golden.description("description: not json\n"), "")


if __name__ == "__main__":
    unittest.main()
