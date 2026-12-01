//! `cargo loco task demo:reset`: rebuild the public demo, visualci/demo, from scratch. Its builds show every kind of
//! change (screenshots, a PDF page, JSON, HTML and text; added and removed snapshots), so a new person or agent sees a
//! real review before sending anything. Anyone can read it; nobody outside the demo organization can change it, and
//! the nightly run (a CronJob) undoes anything that did. Pushes its result to `VISUALCI_DEMO_HEARTBEAT_URL`.

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

use crate::{
    blobstore::BlobStore,
    models::{_entities::users, organizations, projects},
    settings::Settings,
};

/// The demo's organization and project: app.visualci.com/visualci/demo.
pub const ORG: &str = "visualci";
pub const PROJECT: &str = "demo";
/// The demo organization's only member, who approves one of its builds.
const OWNER_EMAIL: &str = "demo@visualci.com";

pub struct DemoReset;

#[async_trait]
impl Task for DemoReset {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "demo:reset".to_string(),
            detail: "Rebuild the public demo project (visualci/demo).\nUsage:\ncargo loco task demo:reset".to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, _vars: &task::Vars) -> Result<()> {
        let result = reset(ctx).await;
        crate::heartbeat::push("VISUALCI_DEMO_HEARTBEAT", result.as_ref().map(|_| ()).map_err(ToString::to_string))
            .await;
        let builds = result?;
        println!("demo reset: {ORG}/{PROJECT} has {builds} builds");
        Ok(())
    }
}

/// Rebuild the demo; returns how many builds it has.
///
/// # Errors
/// On a database or storage error, or when the `visualci` organization belongs to someone else.
pub async fn reset(ctx: &AppContext) -> Result<usize> {
    let db = &ctx.db;
    let owner = match users::Entity::find().filter(users::Column::Email.eq(OWNER_EMAIL)).one(db).await? {
        Some(u) => u,
        None => {
            users::ActiveModel {
                pid: Set(Uuid::new_v4()),
                email: Set(OWNER_EMAIL.to_string()),
                password: Set(String::new()),
                api_key: Set(format!("lo-{}", Uuid::new_v4())),
                name: Set("VisualCI demo".to_string()),
                ..Default::default()
            }
            .insert(db)
            .await?
        }
    };
    // The demo's own account isn't a sign-up: nobody should be emailed about it, and /status's
    // oldest_unnotified_signup_seconds mustn't wait for it.
    if owner.signup_notified_at.is_none() {
        let mut a = owner.clone().into_active_model();
        a.signup_notified_at = Set(Some(chrono::Utc::now().into()));
        a.update(db).await?;
    }
    let org = match organizations::Model::find_by_slug(db, ORG).await {
        Ok(org) => org,
        Err(_) => organizations::Model::create_with_admin(db, ORG, "VisualCI", owner.id).await?,
    };
    if org.role_of(db, owner.id).await?.is_none() {
        return Err(Error::string(&format!("the {ORG} organization exists and isn't the demo's")));
    }
    let project = match projects::Model::find_by_slugs(db, ORG, PROJECT).await {
        Ok(p) => p,
        Err(_) => projects::Model::create(db, org.id, PROJECT, "Demo").await?,
    };
    // Start over: the builds go, and their snapshots, pages and baselines with them.
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "UPDATE projects SET public = true WHERE id = $1",
        [project.id.into()],
    ))
    .await?;
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "DELETE FROM builds WHERE project_id = $1",
        [project.id.into()],
    ))
    .await?;
    let settings = Settings::from_context(ctx)?;
    let store = BlobStore::from_context(ctx)?;
    super::screenshots_seed::demo_builds(db, &store, &settings.renderer_version, &project, owner.id).await?;
    let builds = crate::models::builds::Model::recent(db, project.id, 100).await?.len();
    Ok(builds)
}
