//! `cargo loco task org:set-plan org:<slug> plan:<free|team|staff>`: put an organization on a plan by hand. For
//! DocSpring's own organizations (Staff: unlimited, never offered) and for support. Team normally comes from a Stripe
//! subscription, so setting it here doesn't bill anyone.

use loco_rs::prelude::*;

use crate::models::organizations::{self, FREE, STAFF, TEAM};

pub struct OrgSetPlan;

#[async_trait]
impl Task for OrgSetPlan {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "org:set-plan".to_string(),
            detail: "Put an organization on a plan.\nUsage:\ncargo loco task org:set-plan org:docspring plan:staff"
                .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let slug = vars.cli_arg("org").map_err(|_| Error::string("org is required"))?;
        let plan = vars.cli_arg("plan").map_err(|_| Error::string("plan is required"))?;
        if ![FREE.id, TEAM.id, STAFF.id].contains(&plan) {
            return Err(Error::string("plan must be free, team or staff"));
        }
        let org = organizations::Model::find_by_slug(&ctx.db, slug)
            .await
            .map_err(|_| Error::string(&format!("no organization {slug}")))?;
        let mut active = org.into_active_model();
        active.plan = Set(plan.to_string());
        active.update(&ctx.db).await?;
        println!("{slug} is on the {plan} plan");
        Ok(())
    }
}
