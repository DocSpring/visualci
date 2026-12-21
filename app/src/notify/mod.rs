//! Transactional emails (sc-8900, the emails side), ported from today's server. Each email is rendered from a
//! [`Kind`], recorded in the `emails` outbox under a `dedupe_key` that names the event and its period (so a threshold
//! emails once a month, an invoice once), and sent through Postmark by [`DeliverEmails`]: queued right after an email
//! is, and scheduled every five minutes for anything left over. A failed send stays pending and is retried; after five
//! attempts it's marked failed for staff to retry or dismiss. Billing emails go to an organization's billing email, or
//! else its admins; security emails go to the person concerned. People can turn off low-credit warnings and
//! receipt-style emails, and the reminders of builds waiting for their review (`review_reminders`); security, billing
//! problems and running out can't be.

pub mod bounces;
pub mod first_build;
pub mod outbox;
pub mod postmark;
pub mod render;
pub mod review_reminders;

pub use outbox::{DeliverEmails, To, queue, queue_in};
pub use render::{About, Kind, Paused, Preference, Rendered, WaitingBuild, render};

use laravel::event::{Event, listener};

use crate::auth::memberships::MembershipChanged;

/// Someone joined an organization or left it: tell them.
#[listener]
pub async fn membership_changed(event: Event<MembershipChanged>) -> laravel::Result<()> {
    let kind = match event.role {
        Some(role) => Kind::AddedToOrg { role: role.as_str().to_string() },
        None => Kind::RemovedFromOrg,
    };
    let key = format!("{}:{}:{}:{}", kind.name(), event.organization_id, event.user_id, event.changed_at);
    queue(&kind, To::User(event.user_id), Some(event.organization_id), &key).await?;
    Ok(())
}

/// An admin changed whether someone can review in a project: tell them.
#[listener]
pub async fn approval_changed(event: Event<crate::domain::approver_lists::ApprovalChanged>) -> laravel::Result<()> {
    let project = crate::models::Project::find_or_fail(event.project_id).await?;
    let by = match event.by {
        Some(id) => crate::models::User::find(id).await?.map_or_else(|| "An admin".to_string(), |u| u.name),
        None => "An admin".to_string(),
    };
    let who = crate::domain::approvers::who_approves(&crate::domain::approvers::rules(&project).await?);
    let kind = Kind::ApprovalChanged { project: project.slug.clone(), can_review: event.can_review, by, who };
    let key = format!("{}:{}:{}:{}", kind.name(), event.project_id, event.user_id, event.changed_at);
    queue(&kind, To::User(event.user_id), Some(project.organization_id), &key).await?;
    Ok(())
}
