//! Events the domain fires for the other side's listeners (sc-8900): forge checks and PR comments, live updates,
//! billing and emails listen to them. Each listener decides whether to queue its work.

/// A build's state, review or snapshots changed: its forge check, PR comment, live updates and gallery follow.
#[derive(laravel::event::Event, Clone, Debug)]
pub struct BuildChanged {
    pub build_id: i64,
}

/// A build spent credits: billing may reload a pack (Team, automatic packs) and notices may go out.
#[derive(laravel::event::Event, Clone, Debug)]
pub struct CreditsSpent {
    pub organization_id: i64,
}

/// An organization has no credits left for a build about to be compared. Its listeners run before the build is
/// stopped: billing tries an automatic reload, and the domain checks the credits again afterwards.
#[derive(laravel::event::Event, Clone, Debug)]
pub struct CreditsRanOut {
    pub organization_id: i64,
}

/// A build was stopped because its organization is out of credits: its admins hear about it (once a month).
#[derive(laravel::event::Event, Clone, Debug)]
pub struct BuildStoppedForCredits {
    pub build_id: i64,
    pub organization_id: i64,
}

/// An agent or a person sent feedback about VisualCI (`support_send`, the API's feedback endpoint): the team's agents
/// hear about it as `feedback.received` (`domain::feedback_events`).
#[derive(laravel::event::Event, Clone, Debug)]
pub struct FeedbackReceived {
    pub feedback_id: i64,
}
