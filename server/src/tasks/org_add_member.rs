//! `cargo loco task org:add-member org:<slug> user:<email or GitHub login> role:<owner|admin|member>`: add an
//! existing user to an organization, or change their role there. For support: someone who signed in with an account
//! other than the one their organization was created for. The role defaults to `member`.

use loco_rs::prelude::*;

use crate::models::{
    _entities::{memberships, users},
    organizations,
};

pub struct OrgAddMember;

#[async_trait]
impl Task for OrgAddMember {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "org:add-member".to_string(),
            detail: "Add a user (by email or GitHub login) to an organization.\nUsage:\ncargo loco task org:add-member org:acme user:octocat role:owner".to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let slug = vars.cli_arg("org").map_err(|_| Error::string("org is required"))?;
        let who = vars.cli_arg("user").map_err(|_| Error::string("user is required"))?;
        let role = vars.cli_arg("role").map_or("member", |r| r);
        if !["owner", "admin", "member"].contains(&role) {
            return Err(Error::string("role must be owner, admin or member"));
        }
        let org = organizations::Model::find_by_slug(&ctx.db, slug)
            .await
            .map_err(|_| Error::string(&format!("no organization {slug}")))?;
        let user = users::Entity::find()
            .filter(
                Condition::any()
                    .add(users::Column::Email.eq(who))
                    .add(users::Column::GithubLogin.eq(who)),
            )
            .one(&ctx.db)
            .await?
            .ok_or_else(|| Error::string(&format!("no user with the email or GitHub login {who}")))?;
        let existing = memberships::Entity::find()
            .filter(memberships::Column::OrganizationId.eq(org.id))
            .filter(memberships::Column::UserId.eq(user.id))
            .one(&ctx.db)
            .await?;
        match existing {
            Some(m) => {
                let mut a = m.into_active_model();
                a.role = Set(role.to_string());
                a.update(&ctx.db).await?;
            }
            None => {
                memberships::ActiveModel {
                    organization_id: Set(org.id),
                    user_id: Set(user.id),
                    role: Set(role.to_string()),
                    ..Default::default()
                }
                .insert(&ctx.db)
                .await?;
            }
        }
        println!("{} ({}) is now {role} of {}", user.email, user.github_login.unwrap_or_default(), org.slug);
        Ok(())
    }
}
