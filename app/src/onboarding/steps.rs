//! The steps someone takes before they have a project, each recorded once per person for the stuck alerts: a [`Step`]
//! the app sees on the way, and where GitHub's setup redirect left them ([`SetupOutcome`]).

use laravel::db;

/// A step someone signed in takes before they have a project, recorded once per person (by [`record`]) so the stuck
/// alert can say what they did besides not installing. Staff and the demo record nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Install on GitHub (`GET /github/install` on its way to GitHub), so the alert can tell "never clicked" from
    /// "clicked, then stopped on GitHub's page".
    InstallClicked,
    /// The demo project or one of its builds, loaded signed in.
    DemoOpened,
    /// The create-a-project-by-hand form, opened (the app posts it).
    CreateFormOpened,
    /// The setup checklist's "run VisualCI locally" link (`GET /cli/local` on its way to the docs).
    DocsOpened,
    /// The setup prompt for a coding agent, copied from the setup checklist or an empty project's page (the app posts it).
    PromptCopied,
}

impl Step {
    fn kind(self) -> &'static str {
        match self {
            Self::InstallClicked => "install_clicked",
            Self::DemoOpened => "demo_opened",
            Self::CreateFormOpened => "create_form_opened",
            Self::DocsOpened => "docs_opened",
            Self::PromptCopied => "prompt_copied",
        }
    }

    fn did(self) -> &'static str {
        match self {
            Self::InstallClicked => "clicked Install on GitHub",
            Self::DemoOpened => "opened the demo build",
            Self::CreateFormOpened => "opened the create-project form",
            Self::DocsOpened => "opened the run-locally docs",
            Self::PromptCopied => "copied the setup prompt for a coding agent",
        }
    }
}

/// Record `step` for the user, once per person. Staff and the demo record nothing.
///
/// # Errors
/// On a database error.
pub async fn record(user_id: i64, step: Step) -> laravel::Result<()> {
    let (kind, did) = (step.kind(), step.did());
    db::query!(
        "INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT {kind} || ':' || u.id, {kind}, 'user:' || u.id, 'User ' || u.id || ' ' || {did} \
           || COALESCE(' (organizations: ' || (SELECT string_agg(o.slug, ', ' ORDER BY o.id) FROM memberships m \
                JOIN organizations o ON o.id = m.organization_id WHERE m.user_id = u.id) || ')', '') \
         FROM users u WHERE u.id = {user_id} AND NOT u.staff AND u.email <> 'demo@visualci.com' \
         ON CONFLICT (key) DO NOTHING"
    )
    .statement()
    .await
    .map(|_| ())
}

/// [`record`] from a request on its way somewhere else: a failure is logged, never in the way.
pub async fn note(user_id: i64, step: Step) {
    if let Err(e) = record(user_id, step).await {
        tracing::warn!(error = %e, step = step.kind(), "couldn't record an onboarding step");
    }
}

/// Where `/github/setup` (GitHub's redirect after an install) left someone signed in, named after what they saw.
/// Recorded once per person and outcome ([`setup_reached`]); the stuck alert lists them in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupOutcome {
    /// Set up: sent on to the installation's repository picker.
    SetUp,
    /// Sent through GitHub's sign-in again, so it lists the installation's repositories.
    SignInAgain,
    /// The "Finding your GitHub repositories…" page, while that listing runs.
    Listing,
    /// No `state` from this browser's install: sent to their organization's page, to set it up with a click.
    OrgPage,
    /// No installation ID: "Waiting for GitHub", an organization owner still has to approve the install.
    Approval,
    /// A page saying it went wrong, with its text.
    Error(String),
}

impl SetupOutcome {
    fn kind(&self) -> &'static str {
        match self {
            Self::SetUp => "set_up",
            Self::SignInAgain => "sign_in_again",
            Self::Listing => "listing",
            Self::OrgPage => "org_page",
            Self::Approval => "approval",
            Self::Error(_) => "error",
        }
    }

    fn saw(&self) -> String {
        match self {
            Self::SetUp => "reached the repository picker".into(),
            Self::SignInAgain => "was sent through GitHub's sign-in again to list its repositories".into(),
            Self::Listing => "waited while their GitHub repositories were listed".into(),
            Self::OrgPage => "was sent to their organization's page to set it up with a click".into(),
            Self::Approval => "saw \"Waiting for GitHub\": an organization owner has to approve the install".into(),
            Self::Error(text) => format!("saw an error: {}", text.chars().take(300).collect::<String>()),
        }
    }
}

/// Record where `/github/setup` left the user, once per outcome. Logged on failure, never in the way of the page.
pub async fn setup_reached(user_id: i64, installation_id: Option<&str>, outcome: &SetupOutcome) {
    let (kind, saw) = (outcome.kind(), outcome.saw());
    let installation = installation_id.map_or_else(|| "none".to_string(), str::to_string);
    let recorded = db::query!(
        "INSERT INTO onboarding_events (key, kind, subject, summary) \
         SELECT 'setup_' || {kind} || ':' || u.id, 'setup_page', 'user:' || u.id, \
           'User ' || u.id || ' on the GitHub App setup page (installation ' || {installation} || '): ' || {saw} \
         FROM users u WHERE u.id = {user_id} AND NOT u.staff AND u.email <> 'demo@visualci.com' \
         ON CONFLICT (key) DO NOTHING"
    )
    .statement()
    .await;
    if let Err(e) = recorded {
        tracing::warn!(error = %e, outcome = kind, "couldn't record the setup page's outcome");
    }
}
