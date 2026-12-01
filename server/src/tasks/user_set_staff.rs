//! `cargo loco task user:set-staff email:<address> staff:<true|false>`: make a user staff, or not. Staff read every
//! organization's data through the admin MCP server (`/mcp/admin`) and the staff feedback page. Only Nathan and
//! DocSpring's own agents.

use loco_rs::prelude::*;

use crate::models::users;

pub struct UserSetStaff;

#[async_trait]
impl Task for UserSetStaff {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "user:set-staff".to_string(),
            detail:
                "Make a user staff, or not.\nUsage:\ncargo loco task user:set-staff email:nathan@example.com staff:true"
                    .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let email = vars.cli_arg("email").map_err(|_| Error::string("email is required"))?;
        let staff = match vars.cli_arg("staff").map_err(|_| Error::string("staff is required"))? {
            "true" => true,
            "false" => false,
            _ => return Err(Error::string("staff must be true or false")),
        };
        let user = users::Model::find_by_email(&ctx.db, email)
            .await
            .map_err(|_| Error::string(&format!("no user {email}")))?;
        let mut active = user.into_active_model();
        active.staff = Set(staff);
        active.update(&ctx.db).await?;
        println!("{email}: staff {staff}");
        Ok(())
    }
}
