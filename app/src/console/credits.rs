//! Credit overrides from the console (`domain::credit_overrides`): `org:set-credits` for staff, and the daily
//! reminder the schedule runs.

use laravel::console::{Console, clap, command};
use laravel::time::civil::Date;

use super::heartbeat;
use crate::domain::credit_overrides::{self, Actor, Change};

/// `org:set-credits`: raise an organization's monthly credits until a date, or with no end date (leave `--until` out:
/// until staff change it, with no reminder), or end that now (`--clear`). Recorded in
/// `credit_override_audit` as `console`, with the reason. Setting the same values again records it again and changes
/// nothing else.
///
/// `visualci-app org:set-credits --org acme --credits 3000000 --until 2027-06-01 --label "Open source sponsorship"
/// --reason "big open source project, agreed with marketing"`
#[derive(clap::Parser)]
#[command(name = "org:set-credits")]
pub struct OrgSetCredits {
    /// The organization's slug.
    #[arg(long)]
    org: String,
    /// Credits a month while it applies, in place of the plan's (more than the plan's).
    #[arg(long, required_unless_present = "clear", conflicts_with = "clear")]
    credits: Option<i64>,
    /// The last day it applies (UTC), YYYY-MM-DD; after today. Left out: no end date, until staff change it.
    #[arg(long, conflicts_with = "clear")]
    until: Option<Date>,
    /// What the organization's billing page shows, such as "Open source sponsorship".
    #[arg(long, conflicts_with = "clear")]
    label: Option<String>,
    /// Why, for the audit log (not shown to the customer).
    #[arg(long)]
    reason: String,
    /// End the override now: back to the plan's allowance.
    #[arg(long)]
    clear: bool,
}

#[command]
impl OrgSetCredits {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let outcome = match (self.clear, self.credits, self.until) {
            (true, _, _) => credit_overrides::clear(&self.org, &self.reason, Actor::Console).await?,
            (false, Some(credits), until) => {
                let change =
                    Change { org: &self.org, credits, until, label: self.label.as_deref(), reason: &self.reason };
                credit_overrides::set(change, Actor::Console).await?
            }
            (false, None, _) => Err("give --credits (and --until for a temporary raise), or --clear".to_string()),
        };
        let answer = outcome.map_err(laravel::Error::msg)?;
        let line = match answer["override"].as_object() {
            Some(o) => format!(
                "{}: {} credits a month {} ({}), was {}",
                answer["org"].as_str().unwrap_or_default(),
                o["credits"],
                o["until"].as_str().map_or_else(|| "with no end date".to_string(), |d| format!("until {d}")),
                o["label"].as_str().unwrap_or_default(),
                answer["was"]["allowance"]
            ),
            None => format!(
                "{}: back to the plan's {} credits a month, was {}",
                answer["org"].as_str().unwrap_or_default(),
                answer["allowance"],
                answer["was"]["allowance"]
            ),
        };
        console.line(line);
        Ok(())
    }
}

/// `credits:override-reminders`, daily: email the admins of organizations whose credit override ends within a week,
/// once per end date ([`credit_overrides::remind`]). Pushes its result to `VISUALCI_CREDIT_OVERRIDES_HEARTBEAT_URL`
/// (and `_TOKEN`): Gatus alerts on a failed run and on a day with no run.
#[derive(clap::Parser)]
#[command(name = "credits:override-reminders")]
pub struct OverrideReminders;

#[command]
impl OverrideReminders {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let outcome = credit_overrides::remind().await;
        heartbeat::push(
            heartbeat::Heartbeat::CreditOverrides,
            outcome.as_ref().map(|_| ()).map_err(ToString::to_string),
        )
        .await;
        console.line(format!("credits:override-reminders: queued {} emails", outcome?));
        Ok(())
    }
}
