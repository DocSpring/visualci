//! `cargo loco task project:create org:<slug> project:<slug> email:<owner email>`: create an organization (if new),
//! its owner (if new), a project and a project token, and print the token. For bootstrapping an install before
//! GitHub sign-in is set up, and for tests.

use loco_rs::prelude::*;

use crate::{
    models::{_entities::users, organizations, project_tokens, projects},
    settings::Settings,
};

pub struct ProjectCreate;

#[async_trait]
impl Task for ProjectCreate {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "project:create".to_string(),
            detail: "Create an organization, owner, project and project token.\nUsage:\ncargo loco task project:create org:acme project:pdfs email:owner@example.com".to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let org_slug = vars.cli_arg("org").map_err(|_| Error::string("org is required"))?;
        let project_slug = vars.cli_arg("project").map_err(|_| Error::string("project is required"))?;
        let email = vars.cli_arg("email").map_err(|_| Error::string("email is required"))?;
        let settings = Settings::from_context(ctx)?;

        let user = match users::Entity::find().filter(users::Column::Email.eq(email)).one(&ctx.db).await? {
            Some(user) => user,
            None => {
                users::ActiveModel {
                    pid: Set(Uuid::new_v4()),
                    email: Set(email.to_string()),
                    password: Set(String::new()),
                    api_key: Set(format!("lo-{}", Uuid::new_v4())),
                    name: Set(email.split('@').next().unwrap_or("owner").to_string()),
                    ..Default::default()
                }
                .insert(&ctx.db)
                .await?
            }
        };
        let org = match organizations::Model::find_by_slug(&ctx.db, org_slug).await {
            Ok(org) => org,
            Err(_) => {
                organizations::Model::create_with_owner(&ctx.db, org_slug, org_slug, user.id, settings.signup_credits)
                    .await?
            }
        };
        let project = match projects::Model::find_by_slugs(&ctx.db, org_slug, project_slug).await {
            Ok(project) => project,
            Err(_) => projects::Model::create(&ctx.db, org.id, project_slug, project_slug).await?,
        };
        let (_, token) = project_tokens::Model::generate(&ctx.db, project.id, "created by project:create").await?;
        println!("{token}");
        Ok(())
    }
}
