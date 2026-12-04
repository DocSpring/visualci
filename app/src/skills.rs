//! VisualCI's agent skills (skills/ at the repository's root, generated from the docs pages by
//! frontend/scripts/skills.mjs), embedded at build time for the MCP server's `get_skill`.

use include_dir::{Dir, include_dir};

static SKILLS: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../skills");
/// The skills' contents hash (build.rs): reading it makes them part of this crate's compile key, so an edited skill
/// rebuilds it.
const _SKILLS_HASH: &str = env!("VISUALCI_SKILLS_HASH");

/// One skill: its name, description and SKILL.md.
pub struct Skill {
    pub name: &'static str,
    pub description: String,
    pub text: &'static str,
}

/// Every skill, by name.
#[must_use]
pub fn all() -> Vec<Skill> {
    let mut skills: Vec<Skill> = SKILLS
        .dirs()
        .filter_map(|dir| {
            let name = dir.path().file_name()?.to_str()?;
            let text = dir.get_file(dir.path().join("SKILL.md"))?.contents_utf8()?;
            Some(Skill { name, description: description(text), text })
        })
        .collect();
    skills.sort_by_key(|s| s.name);
    skills
}

/// The SKILL.md of the skill called `name`.
#[must_use]
pub fn get(name: &str) -> Option<Skill> {
    all().into_iter().find(|s| s.name == name)
}

/// The front matter's `description:`, a JSON string.
fn description(text: &str) -> String {
    text.lines()
        .find_map(|line| line.strip_prefix("description: "))
        .and_then(|raw| serde_json::from_str::<String>(raw).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_skill_has_a_description_and_the_main_one_lists_the_others() {
        let skills = super::all();
        assert!(skills.len() > 10, "{}", skills.len());
        for s in &skills {
            assert!(s.description.contains("Use when"), "{}", s.name);
        }
        let main = super::get("visualci").unwrap();
        for s in skills.iter().filter(|s| s.name != "visualci") {
            assert!(main.text.contains(&format!("`{}`", s.name)), "{} isn't listed", s.name);
        }
    }
}
