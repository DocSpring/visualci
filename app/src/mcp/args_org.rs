//! `update_organization`'s arguments: what an organization's settings page edits.

use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateOrgArgs {
    /// The organization's slug (its current one, or one it had before).
    pub org: String,
    /// A new display name. Leave it out to keep it.
    #[serde(default)]
    pub name: Option<String>,
    /// A new slug: lowercase letters, digits and dashes, not a reserved word. Leave it out to keep it.
    #[serde(default)]
    pub slug: Option<String>,
    /// The diff threshold new projects start with, 0 to 1 (0 compares exactly). Existing projects keep their own.
    #[serde(default)]
    pub project_threshold: Option<f64>,
    /// `true`: new projects start with VisualCI's defaults for each snapshot's kind (a screenshot at 0.05 with
    /// anti-aliasing ignored, a PDF exactly) in place of one threshold. A `project_threshold` sent with it wins.
    #[serde(default)]
    pub project_default_diff_options: Option<bool>,
    /// Whether new projects comment on pull requests whose builds are all unchanged.
    #[serde(default)]
    pub project_comment_when_unchanged: Option<bool>,
    /// Where billing emails go instead of the admins. An empty string sends them to the admins again.
    #[serde(default)]
    pub billing_email: Option<String>,
}

impl UpdateOrgArgs {
    /// What the arguments change ([`crate::auth::orgs::change`]).
    #[must_use]
    pub fn change(self, by: &str) -> crate::auth::orgs::Change {
        crate::auth::orgs::Change {
            name: self.name,
            slug: self.slug,
            project_threshold: self.project_threshold,
            project_default_diff_options: self.project_default_diff_options,
            project_comment_when_unchanged: self.project_comment_when_unchanged,
            billing_email: self.billing_email,
            changed_by: Some(by.to_string()),
        }
    }
}
