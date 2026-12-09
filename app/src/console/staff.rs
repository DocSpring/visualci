//! Staff commands, run in a web pod (`visualci-app <command>`), ported from the Loco server's tasks with the same
//! arguments and behaviour: make someone staff, add someone to an organization, put an organization on a plan, delete
//! an empty organization, and set up the Stripe catalog; and link a GitHub App installation to an organization. Each
//! refuses clearly (an error naming what's wrong) where the old task did, and running one again with the same
//! arguments changes nothing more.

use laravel::console::{Console, clap, command};
use laravel::db;

use crate::auth::Role;
use crate::auth::memberships::MembershipChanged;
use crate::billing::stripe::{self, Method};
use crate::models::{Organization, User};

fn refuse(message: impl Into<String>) -> laravel::Error {
    laravel::Error::msg(message.into())
}

async fn organization(slug: &str) -> laravel::Result<Organization> {
    Organization::by_slug(slug).await?.ok_or_else(|| refuse(format!("no organization {slug}")))
}

/// The configured Stripe key, or why there's none.
fn stripe_key(why: &str) -> laravel::Result<String> {
    laravel::config()
        .section::<crate::config::Stripe>()
        .secret_key
        .clone()
        .filter(|k| !k.is_empty())
        .ok_or_else(|| refuse(why))
}

/// `user:set-staff --email <address> --staff <true|false>`: make a user staff, or not. Staff read every
/// organization's data through the admin MCP server (`/mcp/admin`) and the staff pages. Only Nathan and DocSpring's own
/// agents. Taking staff away also revokes their admin connections ([`revoke_admin_connections`]).
#[derive(clap::Parser)]
#[command(name = "user:set-staff")]
pub struct UserSetStaff {
    /// The user's email address.
    #[arg(long)]
    email: String,
    /// `true` or `false`.
    #[arg(long, action = clap::ArgAction::Set)]
    staff: bool,
}

#[command]
impl UserSetStaff {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let (email, staff) = (self.email.trim().to_lowercase(), self.staff);
        let updated: Option<(i64, String)> = db::query!(
            "UPDATE users SET staff = {staff}, updated_at = now() WHERE lower(email) = {email} RETURNING id, pid::text"
        )
        .select()
        .await?
        .first()
        .map(|r| Ok::<_, laravel::Error>((r.try_get("id")?, r.try_get("pid")?)))
        .transpose()?;
        let Some((_, pid)) = updated else { return Err(refuse(format!("no user {}", self.email))) };
        if staff {
            console.line(format!("{}: staff true", self.email));
        } else {
            let revoked = revoke_admin_connections(&pid).await?;
            console.line(format!("{}: staff false; {revoked} admin connections revoked", self.email));
        }
        Ok(())
    }
}

/// Ends every OAuth connection of someone's to the admin MCP endpoint (`/mcp/admin`, the only resource that grants the
/// `admin` scope): its access and refresh tokens stop working, and a code not yet exchanged can't be. The endpoint also
/// checks `users.staff` on every call; this makes the tokens themselves useless. Their other connections (`mcp`) are
/// left alone. Returns how many connections it ended.
///
/// oauth-provider-laravel does the revoking (`OAuth::disconnect_resource`), so it follows that crate's tables. Every
/// admin resource the OAuth server is configured with is covered, and the one the endpoint checks tokens against.
///
/// # Errors
/// On a database error.
pub async fn revoke_admin_connections(subject: &str) -> laravel::Result<u64> {
    let oauth = laravel::container::resolve::<oauth_provider_laravel::OAuth>().await?;
    let mut resources: Vec<String> =
        oauth.config().resources.iter().filter(|r| crate::auth::oauth::is_admin_resource(r)).cloned().collect();
    resources.push(crate::mcp::admin::resource());
    resources.sort();
    resources.dedup();
    let mut revoked = 0;
    for resource in &resources {
        revoked += oauth.disconnect_resource(subject, resource).await?.families;
    }
    Ok(revoked)
}

/// `org:add-member --org <slug> --user <email or forge login> [--role admin|member|read]`: add an existing user to an
/// organization, or change their role there, as staff (`memberships.source = staff`, which the forge's sync never
/// changes). For support: someone whose forge permission doesn't cover them. The role defaults to `member`. Someone new
/// to the organization is told, as an invitation's joiner is.
#[derive(clap::Parser)]
#[command(name = "org:add-member")]
pub struct OrgAddMember {
    /// The organization's slug.
    #[arg(long)]
    org: String,
    /// The user's email address, or a forge login (`octocat` or `@octocat`).
    #[arg(long)]
    user: String,
    /// `admin`, `member` or `read`.
    #[arg(long, default_value = "member")]
    role: String,
}

#[command]
impl OrgAddMember {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let role = Role::parse(&self.role).ok_or_else(|| refuse("role must be admin, member or read"))?;
        let org = organization(&self.org).await?;
        let login = self.user.trim_start_matches('@').to_lowercase();
        let email = self.user.to_lowercase();
        let user: Option<Option<i64>> = db::query!(
            "SELECT COALESCE((SELECT user_id FROM identities WHERE lower(login) = {login} ORDER BY id LIMIT 1), \
               (SELECT id FROM users WHERE lower(email) = {email} LIMIT 1))"
        )
        .scalar()
        .await?;
        let user = match user.flatten() {
            Some(id) => User::find_or_fail(id).await?,
            None => return Err(refuse(format!("no user with the email or forge login {}", self.user))),
        };
        let (org_id, user_id, role_name) = (org.id, user.id, role.as_str());
        let added: Option<i64> = db::query!(
            "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
             VALUES ({org_id}, {user_id}, {role_name}, 'staff', now(), now()) \
             ON CONFLICT (organization_id, user_id) DO NOTHING RETURNING id"
        )
        .scalar()
        .await?;
        if added.is_some() {
            MembershipChanged::now(org_id, user_id, Some(role)).dispatch().await?;
        } else {
            db::query!(
                "UPDATE memberships SET role = {role_name}, source = 'staff', synced_at = NULL, updated_at = now() \
                 WHERE organization_id = {org_id} AND user_id = {user_id}"
            )
            .update()
            .await?;
        }
        console.line(format!("{} is now {} of {} (staff)", user.email, role.as_str(), org.slug));
        Ok(())
    }
}

/// `org:set-plan --org <slug> --plan <free|team|staff>`: put an organization on a plan by hand. For DocSpring's own
/// organizations (Staff: unlimited, never offered) and for support. Team normally comes from a Stripe subscription, so
/// setting it here doesn't bill anyone.
#[derive(clap::Parser)]
#[command(name = "org:set-plan")]
pub struct OrgSetPlan {
    /// The organization's slug.
    #[arg(long)]
    org: String,
    /// `free`, `team` or `staff`.
    #[arg(long)]
    plan: String,
}

#[command]
impl OrgSetPlan {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let plan = self.plan.clone();
        if ![crate::billing::FREE.id, crate::billing::TEAM.id, crate::billing::STAFF.id].contains(&plan.as_str()) {
            return Err(refuse("plan must be free, team or staff"));
        }
        let id = organization(&self.org).await?.id;
        db::query!(
            "UPDATE organizations SET plan = {plan}, allowance_anchor = NULL, team_ends_at = NULL, updated_at = now() WHERE id = {id}"
        )
        .update()
        .await?;
        console.line(format!("{} is on the {} plan", self.org, self.plan));
        Ok(())
    }
}

/// `org:delete --org <slug>`: delete an empty organization (a test or a mistake) and its Stripe customer. It refuses
/// an organization with projects, a subscription or any Stripe invoice: those have data or money attached and need a
/// person's decision, not a command.
#[derive(clap::Parser)]
#[command(name = "org:delete")]
pub struct OrgDelete {
    /// The organization's slug.
    #[arg(long)]
    org: String,
}

#[command]
impl OrgDelete {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let slug = &self.org;
        let org = organization(slug).await?;
        let id = org.id;
        let projects: i64 =
            db::query!("SELECT COUNT(*) FROM projects WHERE organization_id = {id}").scalar().await?.unwrap_or(0);
        if projects > 0 {
            return Err(refuse(format!("{slug} has {projects} projects; not deleting it")));
        }
        if org.stripe_subscription_id.is_some() {
            return Err(refuse(format!("{slug} has a Stripe subscription; not deleting it")));
        }
        if let Some(customer) = &org.stripe_customer_id {
            let key = stripe_key("the organization has a Stripe customer, but Stripe isn't configured")?;
            let customer_query = ("customer", customer.clone());
            let subs = stripe::get(
                &key,
                "subscriptions",
                &[customer_query.clone(), ("status", "all".into()), ("limit", "1".into())],
            )
            .await?;
            let invoices = stripe::get(&key, "invoices", &[customer_query, ("limit", "1".into())]).await?;
            let has = |v: &serde_json::Value| v["data"].as_array().is_some_and(|d| !d.is_empty());
            if has(&subs) || has(&invoices) {
                return Err(refuse(format!("{customer} has subscriptions or invoices; not deleting it")));
            }
            stripe::request(&key, Method::Delete, &format!("customers/{customer}"), &[], None).await?;
            console.line(format!("deleted Stripe customer {customer}"));
        }
        db::query!("DELETE FROM organizations WHERE id = {id}").delete().await?;
        console.line(format!("deleted organization {slug}"));
        Ok(())
    }
}

/// `stripe:setup`: create or update VisualCI's Stripe products, prices (Team monthly, the credit pack) and customer
/// portal configuration. The app does the same the first time it needs them, so this is for checking a new Stripe
/// account, or applying a price change before anyone pays.
#[derive(clap::Parser)]
#[command(name = "stripe:setup")]
pub struct StripeSetup;

#[command]
impl StripeSetup {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let key = stripe_key("Stripe isn't configured (VISUALCI_STRIPE_SECRET_KEY)")?;
        let catalog = stripe::ensure_catalog(&key).await?;
        console.line(format!(
            "Team price {}, credit pack price {}, portal configuration {}",
            catalog.team_price, catalog.pack_price, catalog.portal_configuration
        ));
        Ok(())
    }
}

/// `github:link-installation --installation <id> --org <slug> --account-id <id> --account-login <login>
/// --account-type <Organization|User> [--set-up-by <email or GitHub login>] --reason "<why>"`: record that an
/// installation of the GitHub App is set up for an organization, as setting it up in the app would, for an
/// organization made by hand (production's docspring at cutover). The account is GitHub's (`gh api orgs/<login>` or
/// `users/<login>` gives its `id`). It refuses an installation already set up for another organization, and writes an
/// `admin_audit` row (client `console`). Running it again changes nothing more.
#[derive(clap::Parser)]
#[command(name = "github:link-installation")]
pub struct GithubLinkInstallation {
    /// GitHub's ID for the installation.
    #[arg(long)]
    installation: String,
    /// The organization's slug.
    #[arg(long)]
    org: String,
    /// GitHub's ID for the account the App is installed on.
    #[arg(long)]
    account_id: String,
    /// The account's login.
    #[arg(long)]
    account_login: String,
    /// `Organization` or `User`.
    #[arg(long)]
    account_type: String,
    /// Who set it up: a user's email or GitHub login.
    #[arg(long)]
    set_up_by: Option<String>,
    /// Why, for the audit log.
    #[arg(long)]
    reason: String,
}

#[command]
impl GithubLinkInstallation {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        if !["Organization", "User"].contains(&self.account_type.as_str()) {
            return Err(refuse("account-type must be Organization or User"));
        }
        let all_digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
        if !all_digits(&self.installation) || !all_digits(&self.account_id) {
            return Err(refuse("installation and account-id are GitHub's numeric IDs"));
        }
        if self.reason.trim().is_empty() {
            return Err(refuse("give a reason"));
        }
        let org = organization(&self.org).await?;
        let set_up_by: Option<i64> = match &self.set_up_by {
            Some(who) => {
                let who = who.to_lowercase();
                let found: Option<Option<i64>> = db::query!(
                    "SELECT COALESCE((SELECT user_id FROM identities WHERE forge = 'github' AND site = '' \
                       AND lower(login) = {who} ORDER BY id LIMIT 1), \
                     (SELECT id FROM users WHERE lower(email) = {who} LIMIT 1))"
                )
                .scalar()
                .await?;
                Some(found.flatten().ok_or_else(|| refuse(format!("no user with the email or GitHub login {who}")))?)
            }
            None => None,
        };
        let (id, account_id, login, kind, org_id) = (
            self.installation.clone(),
            self.account_id.clone(),
            self.account_login.clone(),
            self.account_type.clone(),
            org.id,
        );
        let elsewhere: Option<String> = db::query!(
            "SELECT o.slug FROM github_installations g JOIN organizations o ON o.id = g.organization_id \
             WHERE g.installation_id = {id} AND g.organization_id <> {org_id}"
        )
        .scalar()
        .await?;
        if let Some(slug) = elsewhere {
            return Err(refuse(format!("installation {id} is set up for {slug}: not moving it")));
        }
        let arguments = serde_json::json!({
            "installation": id, "org": org.slug, "account_id": account_id, "account_login": login,
            "account_type": kind, "set_up_by": self.set_up_by,
        })
        .to_string();
        let reason = self.reason.clone();
        db::transaction(async |_| {
            db::query!(
                "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, \
                   organization_id, set_up_by) \
                 VALUES ({id}, {account_id}, {login}, {kind}, {org_id}, {set_up_by}) \
                 ON CONFLICT (installation_id) DO UPDATE SET organization_id = EXCLUDED.organization_id, \
                   set_up_by = COALESCE(github_installations.set_up_by, EXCLUDED.set_up_by), \
                   account_id = EXCLUDED.account_id, account_login = EXCLUDED.account_login, \
                   account_type = EXCLUDED.account_type, deleted_at = NULL, updated_at = now()"
            )
            .insert()
            .await?;
            db::query!(
                "INSERT INTO admin_audit (user_id, client, agent, tool, arguments, reason, ok) \
                 VALUES (NULL, 'console', NULL, 'github:link-installation', {arguments}::jsonb, {reason}, true)"
            )
            .insert()
            .await?;
            Ok(())
        })
        .await?;
        console.line(format!("installation {} ({}) is set up for {}", self.installation, self.account_login, org.slug));
        Ok(())
    }
}

/// `project:grant-open-source --project <org/slug> --reason "<why>" [--revoke]`: count a project as open source when
/// its licence file is prose the check can't read word for word, as a person read it (the admin MCP's
/// `set_open_source_granted`, through the same [`crate::forge::open_source_grant::set`]). It counts while the repository
/// is public; `--revoke` takes it back and checks the repository again. Writes an `admin_audit` row (client `console`).
#[derive(clap::Parser)]
#[command(name = "project:grant-open-source")]
pub struct ProjectGrantOpenSource {
    /// The project, as `org/slug`.
    #[arg(long)]
    project: String,
    /// Why: the licence as a person read it. Shown on the project.
    #[arg(long)]
    reason: String,
    /// Take the grant back instead.
    #[arg(long)]
    revoke: bool,
}

#[command]
impl ProjectGrantOpenSource {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let reason = self.reason.trim();
        if reason.chars().count() < 5 {
            return Err(refuse("give a reason (a short sentence), for the audit log"));
        }
        let (org, slug) = self.project.split_once('/').ok_or_else(|| refuse("name the project as org/slug"))?;
        let project = crate::http::api::project_by_slugs(org, slug)
            .await?
            .ok_or_else(|| refuse(format!("no project {}", self.project)))?;
        crate::forge::open_source_grant::set(project.id, (!self.revoke).then_some(reason), None).await?;
        let arguments = serde_json::json!({ "project": self.project, "granted": !self.revoke }).to_string();
        db::query!(
            "INSERT INTO admin_audit (user_id, client, agent, tool, arguments, reason, ok) \
             VALUES (NULL, 'console', NULL, 'project:grant-open-source', {arguments}::jsonb, {reason}, true)"
        )
        .insert()
        .await?;
        let p = crate::models::Project::find_or_fail(project.id).await?;
        // Open source, and whether its builds draw from the pool now, or what's missing (`credits::counts_as_open_source`)
        let pool = match (p.open_source, p.public, p.open_source_withdrawn) {
            (_, _, true) => "no (withdrawn by staff)",
            (false, _, _) => "no (not open source: a grant counts only while the repository is public)",
            (true, false, _) => "no (the project isn't public)",
            (true, true, false) => "yes",
        };
        let (open, note) = (p.open_source, p.open_source_note.unwrap_or_default());
        console.line(format!("{}: open source {open}, open source pool {pool}; {note}", self.project));
        Ok(())
    }
}
