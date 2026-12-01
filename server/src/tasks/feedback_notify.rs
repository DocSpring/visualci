//! `cargo loco task feedback:notify`: email the team about feedback not yet sent (after setting up email, or when
//! /status shows old unsent feedback).

use loco_rs::prelude::*;

pub struct FeedbackNotify;

#[async_trait]
impl Task for FeedbackNotify {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "feedback:notify".to_string(),
            detail: "Email the team about feedback not yet sent.\nUsage:\ncargo loco task feedback:notify".to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, _vars: &task::Vars) -> Result<()> {
        let mut total = 0;
        loop {
            let sent = crate::workers::notify_feedback::notify_pending(ctx).await?;
            total += sent;
            if sent < 20 {
                break;
            }
        }
        let signups = crate::workers::notify_signups::notify_pending(ctx).await?;
        println!("sent {total} feedback and {signups} sign-up emails");
        Ok(())
    }
}
