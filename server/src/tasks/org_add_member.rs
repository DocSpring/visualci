//! `cargo loco task org:add-member org:<slug> user:<email or forge login> role:<admin|member|read>`: add an existing
//! user to an organization, or change their role there, as staff (`memberships.source = staff`, which the forge's
//! sync never changes). For support: someone whose forge permission doesn't cover them. The role defaults to
//! `member`.

use loco_rs::prelude::*;

use crate::models::{
    _entities::{identities, users},
    memberships::{self, Role},
    organizations,
};

pub struct OrgAddMember;

#[async_trait]
impl Task for OrgAddMember {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "org:add-member".to_string(),
            detail: "Add a user (by email or forge login) to an organization as staff.\nUsage:\ncargo loco task org:add-member org:acme user:octocat role:admin".to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let slug = vars.cli_arg("org").map_err(|_| Error::string("org is required"))?;
        let who = vars.cli_arg("user").map_err(|_| Error::string("user is required"))?;
        let role = vars.cli_arg("role").map_or("member", |r| r);
        let role = Role::parse(role).ok_or_else(|| Error::string("role must be admin, member or read"))?;
        let org = organizations::Model::find_by_slug(&ctx.db, slug)
            .await
            .map_err(|_| Error::string(&format!("no organization {slug}")))?;
        let login = who.trim_start_matches('@');
        let by_login = identities::Entity::find()
            .filter(sea_orm::sea_query::Expr::cust_with_values("lower(login) = $1", [login.to_lowercase()]))
            .one(&ctx.db)
            .await?;
        let user = match by_login {
            Some(i) => users::Entity::find_by_id(i.user_id).one(&ctx.db).await?,
            None => {
                users::Entity::find()
                    .filter(sea_orm::sea_query::Expr::cust_with_values("lower(email) = $1", [who.to_lowercase()]))
                    .one(&ctx.db)
                    .await?
            }
        }
        .ok_or_else(|| Error::string(&format!("no user with the email or forge login {who}")))?;
        memberships::Model::grant(&ctx.db, org.id, user.id, role, memberships::STAFF).await?;
        println!("{} is now {} of {} (staff)", user.email, role.as_str(), org.slug);
        Ok(())
    }
}
