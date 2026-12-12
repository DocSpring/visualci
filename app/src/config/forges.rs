//! The forges' settings: the GitHub App, GitLab and Forgejo. Their sign-in OAuth clients are Laravel Rust's own
//! variables, described in [`super::schema`].

use envschema::Settings;

/// The VisualCI GitHub App: checks and comments on pull requests, its webhook, and access that follows GitHub.
/// Sign-in with GitHub is its OAuth client, `GITHUB_CLIENT_ID` and `GITHUB_CLIENT_SECRET` (Laravel Rust, below).
#[derive(Clone, Settings)]
#[settings(title = "GitHub App")]
pub struct GithubApp {
    /// The App's ID.
    #[env("VISUALCI_GITHUB_APP_ID", required_in_production)]
    pub app_id: Option<String>,
    /// The App's private key: its PEM file, base64-encoded to fit on one line.
    #[env("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", secret, required_in_production)]
    pub private_key_base64: Option<String>,
    /// The App's webhook secret. Without it, the webhook (`/webhooks/github`) answers 404.
    #[env("VISUALCI_GITHUB_WEBHOOK_SECRET", secret, required_in_production)]
    pub webhook_secret: Option<String>,
}

/// GitLab, on gitlab.com or a GitLab of your own. Sign-in is its OAuth application, `GITLAB_CLIENT_ID` and
/// `GITLAB_CLIENT_SECRET` (Laravel Rust, below). GitLab has no app installations: a project gives VisualCI access by
/// adding its bot as a member.
#[derive(Clone, Settings)]
#[settings(title = "GitLab")]
pub struct Gitlab {
    /// The GitLab VisualCI's OAuth application and bot are on.
    #[env("VISUALCI_GITLAB_URL", default = "https://gitlab.com")]
    pub url: String,
    /// The bot's personal access token, with the `api` scope: access checks, commit statuses and merge request notes.
    #[env("VISUALCI_GITLAB_BOT_TOKEN", secret)]
    pub bot_token: Option<String>,
    /// The bot's username, for telling people whom to invite.
    #[env("VISUALCI_GITLAB_BOT_USERNAME", default = "visualci")]
    pub bot_username: String,
    /// The addresses gitlab.com sends webhooks from (docs.gitlab.com/user/gitlab_com/, "IP range"). On gitlab.com, a
    /// delivery from anywhere else is refused (`forge::webhook_senders`). GitLab publishes no list to read, so when
    /// `/status` names `gitlab` in `webhook_addresses_suspect`, compare this with that page and update it.
    #[env("VISUALCI_GITLAB_HOOK_ADDRESSES", default = "34.74.90.64/28,34.74.226.0/24")]
    pub hook_addresses: Vec<String>,
    /// Lets requests to an organization's server reach private addresses. Development only, for a local GitLab.
    #[env("VISUALCI_FORGE_PRIVATE_ADDRESSES", default = false)]
    pub private_addresses: bool,
}

/// Forgejo (and Gitea, which shares its API): Codeberg, or a Forgejo of your own. Sign-in is its OAuth application,
/// `FORGEJO_CLIENT_ID` and `FORGEJO_CLIENT_SECRET`, with `read:user read:repository`. Adding a repository asks once
/// more, through a second application (`FORGEJO_HOOKS_CLIENT_ID` and `FORGEJO_HOOKS_CLIENT_SECRET`, with
/// `write:repository`), to add its webhook: that token is used then and never stored. A repository gives VisualCI
/// access by adding its bot as a collaborator.
#[derive(Clone, Settings)]
#[settings(title = "Forgejo")]
pub struct Forgejo {
    /// The Forgejo VisualCI's OAuth applications and bot are on.
    #[env("VISUALCI_FORGEJO_URL", default = "https://codeberg.org")]
    pub url: String,
    /// The bot's access token, with `write:repository`, `write:issue` and `read:user`: commit statuses, pull request
    /// comments and the hourly sync.
    #[env("VISUALCI_FORGEJO_BOT_TOKEN", secret)]
    pub bot_token: Option<String>,
    /// The bot's username, for telling people whom to add.
    #[env("VISUALCI_FORGEJO_BOT_USERNAME", default = "visualci")]
    pub bot_username: String,
    /// Offers signing in with Codeberg (the sign-in pages' button, and a Codeberg repository as a newcomer's first
    /// step). Off by default: VisualCI offers GitHub and GitLab, and other forges only on request.
    /// Someone who already signed in with Codeberg keeps their access, and `/auth/forgejo` still works for them.
    #[env("VISUALCI_FORGEJO_SIGN_IN", default = false)]
    pub sign_in: bool,
}

/// Whether signing in with Codeberg is offered ([`Forgejo::sign_in`]).
#[must_use]
pub fn forgejo_sign_in() -> bool {
    laravel::config().get::<Forgejo>().is_some_and(|f| f.sign_in)
}
