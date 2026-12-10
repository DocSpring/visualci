//! Invitations and members (sc-8900, the auth side), ported from today's server. An admin invites someone by email
//! or GitHub login; the invitation waits for its invitee to accept or decline it in the app, whether or not they
//! already have an account, so nobody joins an organization, or shows among its members, without saying so. Admins
//! change members' roles or remove them, except where the forge decides the membership, and an organization always
//! keeps an admin.

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::Role;
use super::memberships::MembershipChanged;
use crate::forge::ForgeKind;
use crate::models::User;
use crate::notify::{self, Kind, To};

pub fn routes(route: &mut Router) {
    route.get("/api/ui/invitations", mine);
    route.post("/api/ui/invitations/{id}/accept", accept);
    route.post("/api/ui/invitations/{id}/decline", decline);
    route.get("/api/ui/orgs/{org}/members", members);
    route.post("/api/ui/orgs/{org}/invitations", invite);
    route.delete("/api/ui/orgs/{org}/invitations/{id}", withdraw);
    route.patch("/api/ui/orgs/{org}/members/{id}", update_member);
    route.delete("/api/ui/orgs/{org}/members/{id}", remove_member);
    route.post("/api/ui/orgs/{org}/leave", leave);
}

/// Invitation emails an organization may send in a day, and one address may receive from all organizations: inviting,
/// withdrawing and inviting again would otherwise send mail without end, from VisualCI's own domain.
pub const DAILY_PER_ORGANIZATION: i64 = 50;
pub const DAILY_PER_RECIPIENT: i64 = 3;

/// Who an invitation is for: an email address, or a login on a forge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invitee {
    Email(String),
    Login(ForgeKind, String),
}

impl Invitee {
    /// `someone@example.com`, `@octocat` or `octocat` (a GitHub login).
    ///
    /// # Errors
    /// A message when it's neither.
    pub fn parse(input: &str) -> Result<Self, String> {
        let s = input.trim();
        if s.contains('@') && !s.starts_with('@') {
            let (local, domain) = s.split_once('@').unwrap_or_default();
            if local.is_empty() || !domain.contains('.') || s.contains(char::is_whitespace) {
                return Err(format!("{s:?} isn't an email address"));
            }
            return Ok(Self::Email(s.to_lowercase()));
        }
        let login = s.trim_start_matches('@');
        let valid = !login.is_empty()
            && login.len() <= 39
            && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !login.starts_with('-');
        if valid {
            Ok(Self::Login(ForgeKind::Github, login.to_string()))
        } else {
            Err(format!("{s:?} isn't an email address or GitHub login"))
        }
    }

    /// The account it's for when one exists already: a verified email, or a login on github.com or gitlab.com (a
    /// self-managed instance's logins are its own).
    ///
    /// # Errors
    /// On a database error.
    pub async fn account(&self) -> laravel::Result<Option<i64>> {
        match self {
            Self::Email(e) => db::query!(
                "SELECT id FROM users WHERE lower(email) = {e} AND email_verified_at IS NOT NULL ORDER BY id LIMIT 1"
            )
            .scalar()
            .await,
            Self::Login(f, l) => {
                let (forge, login) = (f.as_str(), l.to_lowercase());
                db::query!(
                    "SELECT user_id FROM identities WHERE forge = {forge} AND site = '' AND lower(login) = {login} \
                     ORDER BY id LIMIT 1"
                )
                .scalar()
                .await
            }
        }
    }
}

/// Where an invitation's email goes: the account's address when it's for one, else the address it names (an
/// invitation by login to someone without an account gets no email).
async fn address(invitee: &Invitee, account: Option<i64>) -> laravel::Result<Option<String>> {
    if let Some(id) = account {
        return db::query!("SELECT email FROM users WHERE id = {id}").scalar().await;
    }
    Ok(match invitee {
        Invitee::Email(e) => Some(e.clone()),
        Invitee::Login(..) => None,
    })
}

/// `Err(message)` when an invitation to `address` from organization `org_id` would go over a daily limit.
///
/// # Errors
/// On a database error.
pub async fn may_send(org_id: i64, address: Option<&str>) -> laravel::Result<Result<(), String>> {
    let sent_by_org: i64 = db::query!(
        "SELECT count(*) FROM emails WHERE kind = 'invited' AND organization_id = {org_id} \
         AND created_at > now() - interval '24 hours'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    if sent_by_org >= DAILY_PER_ORGANIZATION {
        return Ok(Err(format!(
            "this organization has sent {DAILY_PER_ORGANIZATION} invitations in the last 24 hours, the limit; try \
             again tomorrow"
        )));
    }
    if let Some(address) = address {
        let received: i64 = db::query!(
            "SELECT count(*) FROM emails WHERE kind = 'invited' AND lower(recipient) = lower({address}) \
             AND created_at > now() - interval '24 hours'"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        if received >= DAILY_PER_RECIPIENT {
            return Ok(Err("that person has been invited too often in the last 24 hours; try again tomorrow".into()));
        }
    }
    Ok(Ok(()))
}

/// The organization by slug (its current one first, then one it had before, as `Organization::by_slug`) and the
/// person's role there; a 404 when they aren't a member. Staff are no exception:
/// their tools are the admin MCP's, with its audit log, never the customer pages.
pub(crate) async fn org_role(user: &User, slug: &str) -> laravel::Result<(i64, String, Role)> {
    let user_id = user.id;
    let row = db::query!(
        "SELECT o.id, o.name, m.role FROM organizations o \
         LEFT JOIN memberships m ON m.organization_id = o.id AND m.user_id = {user_id} WHERE o.id IN (SELECT id FROM organizations WHERE slug = {slug} UNION ALL \
           SELECT organization_id FROM previous_organization_slugs WHERE slug = {slug}) \
         ORDER BY (o.slug = {slug}) DESC LIMIT 1"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    let role = row.try_get::<Option<String>>("role")?.as_deref().and_then(Role::parse);
    let role = match role {
        Some(r) => r,
        None => return Err(laravel::abort(404)),
    };
    Ok((row.try_get("id")?, row.try_get("name")?, role))
}

/// The organization, when the person is an admin there: a member gets a 403, anyone else a 404.
pub(crate) async fn admin_org(user: &User, slug: &str, action: &str) -> laravel::Result<(i64, String)> {
    let (id, name, role) = org_role(user, slug).await?;
    if role < Role::Admin {
        return Err(laravel::abort_with(403, format!("only admins can {action}")));
    }
    Ok((id, name))
}

fn json_of(text: &str) -> laravel::Result<Value> {
    serde_json::from_str(text).map_err(|e| laravel::Error::msg(e.to_string()))
}

fn uuid(s: &str) -> laravel::Result<String> {
    laravel::str::Uuid::parse_str(s).map(|u| u.to_string()).map_err(|_| laravel::abort(404))
}

/// An organization's pending invitations, newest first.
///
/// # Errors
/// On a database error.
pub async fn pending(org_id: i64) -> laravel::Result<Vec<Value>> {
    let rows = db::query!(
        "SELECT json_build_object('id', i.pid, \
           'invitee', COALESCE(i.email, '@' || i.login || CASE i.forge WHEN 'github' THEN ' (GitHub)' \
             WHEN 'gitlab' THEN ' (GitLab)' ELSE '' END), \
           'email', i.email, 'forge', i.forge, 'login', i.login, 'role', i.role, \
           'created_at', to_char(i.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'))::text AS j \
         FROM invitations i WHERE i.organization_id = {org_id} AND i.accepted_at IS NULL ORDER BY i.id DESC"
    )
    .select()
    .await?;
    rows.iter().map(|r| json_of(&r.try_get::<String>("j")?)).collect()
}

/// An organization's members, admins first then by name, with their forge logins; emails only for its admins.
///
/// # Errors
/// On a database error.
pub async fn members_json(org_id: i64, with_emails: bool) -> laravel::Result<Vec<Value>> {
    let rows = db::query!(
        "SELECT json_build_object('id', u.pid, 'name', u.name, \
           'email', CASE WHEN {with_emails} THEN u.email END, 'avatar_url', u.avatar_url, \
           'login', (SELECT login FROM identities WHERE user_id = u.id ORDER BY id LIMIT 1), \
           'identities', COALESCE((SELECT json_agg(json_build_object('forge', forge, 'login', login) ORDER BY id) \
              FROM identities WHERE user_id = u.id), '[]'::json), \
           'role', m.role, 'source', m.source, \
           'synced_at', to_char(m.synced_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'), \
           'since', to_char(m.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'))::text AS j \
         FROM memberships m JOIN users u ON u.id = m.user_id WHERE m.organization_id = {org_id} \
         ORDER BY CASE m.role WHEN 'admin' THEN 0 WHEN 'member' THEN 1 ELSE 2 END, u.name"
    )
    .select()
    .await?;
    rows.iter().map(|r| json_of(&r.try_get::<String>("j")?)).collect()
}

/// `GET /api/ui/orgs/{org}/members`: its members, and its pending invitations for its admins.
pub async fn members(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
) -> laravel::Result<Json<Value>> {
    let (org_id, _, role) = org_role(&user, &org).await?;
    let admin = role == Role::Admin;
    let invitations = if admin { pending(org_id).await? } else { Vec::new() };
    Ok(Json(json!({ "members": members_json(org_id, admin).await?, "invitations": invitations })))
}

/// The pending invitations for a person: recorded for them, or to their verified email, or to one of their logins on
/// github.com or gitlab.com. Newest first, each with its organization and who invited them.
///
/// # Errors
/// On a database error.
pub async fn pending_for(user: &User) -> laravel::Result<Vec<Value>> {
    let user_id = user.id;
    let email = user.email_verified_at.is_some().then(|| user.email.to_lowercase());
    let rows = db::query!(
        "SELECT json_build_object('id', i.pid, 'organization', json_build_object('slug', o.slug, 'name', o.name), \
           'role', i.role, 'invited_by', inviter.name, \
           'created_at', to_char(i.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'))::text AS j \
         FROM invitations i JOIN organizations o ON o.id = i.organization_id \
         LEFT JOIN users inviter ON inviter.id = i.invited_by \
         WHERE i.accepted_at IS NULL AND (i.for_user_id = {user_id} \
           OR (i.email IS NOT NULL AND lower(i.email) = {email}) \
           OR EXISTS (SELECT 1 FROM identities d WHERE d.user_id = {user_id} AND d.site = '' \
                      AND d.forge = i.forge AND lower(d.login) = lower(i.login))) \
         ORDER BY i.id DESC"
    )
    .select()
    .await?;
    rows.iter().map(|r| json_of(&r.try_get::<String>("j")?)).collect()
}

/// The pending invitation `pid` when it's for this person: its ID, organization and role. A 404 otherwise.
async fn theirs(user: &User, pid: &str) -> laravel::Result<(i64, i64, Role)> {
    let pid = uuid(pid)?;
    let user_id = user.id;
    let email = user.email_verified_at.is_some().then(|| user.email.to_lowercase());
    let row = db::query!(
        "SELECT i.id, i.organization_id, i.role FROM invitations i \
         WHERE i.pid = {pid}::uuid AND i.accepted_at IS NULL AND (i.for_user_id = {user_id} \
           OR (i.email IS NOT NULL AND lower(i.email) = {email}) \
           OR EXISTS (SELECT 1 FROM identities d WHERE d.user_id = {user_id} AND d.site = '' \
                      AND d.forge = i.forge AND lower(d.login) = lower(i.login)))"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    let role: String = row.try_get("role")?;
    Ok((row.try_get("id")?, row.try_get("organization_id")?, Role::parse(&role).unwrap_or(Role::Read)))
}

/// `GET /api/ui/invitations`: the signed-in person's pending invitations.
pub async fn mine(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    Ok(Json(json!({ "invitations": pending_for(&user).await? })))
}

#[laravel::input]
#[validate(authenticated)]
pub struct InviteInput {
    /// An email address, or a GitHub login (`octocat` or `@octocat`).
    #[validate(required, max_length(320))]
    invitee: String,
    #[validate(required)]
    role: String,
}

/// `POST /api/ui/orgs/{org}/invitations` (admins): invite someone, or change the role of their pending invitation.
/// It waits for them to accept, whether or not they have an account; they get an email either way when there's an
/// address to send it to.
pub async fn invite(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
    Valid(p): Valid<InviteInput>,
) -> laravel::Result<Json<Value>> {
    let (org_id, _) = admin_org(&user, &org, "invite people").await?;
    Ok(Json(invite_to(org_id, &user, &p.invitee, &p.role).await?))
}

/// Invite `invitee` (an email address or GitHub login) to organization `org_id` as `role`, sent by `by`, or change
/// the role of their pending invitation; returns the invitation as the members page and the MCP server show it. The
/// caller checks that `by` is an admin there. Errors: 422 for an invitee or role it can't read, 429 over a daily
/// limit (staff aren't limited).
///
/// # Errors
/// Those, and database errors.
pub async fn invite_to(org_id: i64, by: &User, invitee: &str, role: &str) -> laravel::Result<Value> {
    let user = by;
    let role = Role::parse(role).ok_or_else(|| laravel::abort_with(422, "role is admin, member or read"))?;
    let invitee = Invitee::parse(invitee).map_err(|e| laravel::abort_with(422, e))?;
    let account = invitee.account().await?;
    let to = address(&invitee, account).await?;
    if !user.staff
        && let Err(e) = may_send(org_id, to.as_deref()).await?
    {
        return Err(laravel::abort_with(429, e));
    }
    let (email, forge, login) = match &invitee {
        Invitee::Email(e) => (Some(e.clone()), None, None),
        Invitee::Login(f, l) => (None, Some(f.as_str().to_string()), Some(l.clone())),
    };
    let (role_name, inviter, pid) = (role.as_str(), user.id, laravel::str::uuid7().to_string());
    let lower_login = login.as_deref().map(str::to_lowercase);
    let existing: Option<i64> = db::query!(
        "SELECT id FROM invitations WHERE organization_id = {org_id} AND accepted_at IS NULL \
         AND ((email IS NOT NULL AND lower(email) = {email}) \
           OR (login IS NOT NULL AND forge = {forge} AND lower(login) = {lower_login}))"
    )
    .scalar()
    .await?;
    let id: i64 = match existing {
        Some(id) => {
            db::query!(
                "UPDATE invitations SET role = {role_name}, for_user_id = COALESCE({account}, for_user_id), \
                 updated_at = now() WHERE id = {id}"
            )
            .update()
            .await?;
            id
        }
        None => db::query!(
            "INSERT INTO invitations (pid, organization_id, email, forge, login, role, invited_by, for_user_id) \
             VALUES ({pid}::uuid, {org_id}, {email}, {forge}, {login}, {role_name}, {inviter}, {account}) RETURNING id"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("no invitation id"))?,
    };
    if let Some(to) = to {
        let kind = Kind::Invited { inviter: user.name.clone(), role: role_name.to_string() };
        notify::queue(&kind, To::Address(to), Some(org_id), &format!("invited:{id}")).await?;
    }
    let row = db::query!("SELECT json_build_object('id', i.pid, \
           'invitee', COALESCE(i.email, '@' || i.login || CASE i.forge WHEN 'github' THEN ' (GitHub)' \
             WHEN 'gitlab' THEN ' (GitLab)' ELSE '' END), \
           'email', i.email, 'forge', i.forge, 'login', i.login, 'role', i.role, \
           'created_at', to_char(i.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"'))::text AS j FROM invitations i WHERE i.id = {id}")
        .select_one()
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    json_of(&row.try_get::<String>("j")?)
}

/// `POST /api/ui/invitations/{id}/accept`: join with its role, or keep a higher one already held (an invitation
/// never lowers a role: otherwise an admin could demote the last admin, or take a forge-derived membership out of the
/// forge's hands by inviting downwards).
pub async fn accept(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<String>,
) -> laravel::Result<Json<Value>> {
    let (invitation, org_id, role) = theirs(&user, &id).await?;
    let (user_id, role_name) = (user.id, role.as_str());
    let joined = db::transaction(async |tx| {
        // Still pending? Withdrawn meanwhile, or accepted by a double click: nothing to do.
        let pending: Option<i64> = db::query!(
            tx,
            "SELECT id FROM invitations WHERE id = {invitation} AND accepted_at IS NULL FOR UPDATE"
        )
        .scalar()
        .await?;
        if pending.is_none() {
            return Ok(None);
        }
        let current: Option<String> = db::query!(
            tx,
            "SELECT role FROM memberships WHERE organization_id = {org_id} AND user_id = {user_id} FOR UPDATE"
        )
        .scalar()
        .await?;
        let joined = match current.as_deref().and_then(Role::parse) {
            None => {
                db::query!(
                    tx,
                    "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
                     VALUES ({org_id}, {user_id}, {role_name}, 'invite', now(), now())"
                )
                .insert()
                .await?;
                true
            }
            Some(r) if r < role => {
                db::query!(
                    tx,
                    "UPDATE memberships SET role = {role_name}, source = 'invite', synced_at = NULL, updated_at = now() \
                     WHERE organization_id = {org_id} AND user_id = {user_id}"
                )
                .update()
                .await?;
                true
            }
            Some(_) => false,
        };
        db::query!(
            tx,
            "UPDATE invitations SET accepted_by = {user_id}, accepted_at = now(), updated_at = now() \
             WHERE id = {invitation}"
        )
        .update()
        .await?;
        Ok(Some(joined))
    })
    .await?;
    let Some(joined) = joined else { return Err(laravel::abort(404)) };
    // They're told, as today's grant does, once the membership is there.
    if joined {
        MembershipChanged::now(org_id, user_id, Some(role)).dispatch().await?;
    }
    let slug: Option<String> = db::query!("SELECT slug FROM organizations WHERE id = {org_id}").scalar().await?;
    Ok(Json(json!({ "slug": slug })))
}

/// `POST /api/ui/invitations/{id}/decline`: it's withdrawn, as if its admin had.
pub async fn decline(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<String>,
) -> laravel::Result<Json<Value>> {
    let (invitation, _, _) = theirs(&user, &id).await?;
    db::query!("DELETE FROM invitations WHERE id = {invitation}").delete().await?;
    Ok(Json(json!({ "ok": true })))
}

/// `DELETE /api/ui/orgs/{org}/invitations/{id}` (admins): withdraw a pending invitation.
pub async fn withdraw(
    Authenticated(user): Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
) -> laravel::Result<Json<Value>> {
    let (org_id, _) = admin_org(&user, &org, "withdraw invitations").await?;
    let pid = uuid(&id)?;
    db::query!(
        "DELETE FROM invitations WHERE pid = {pid}::uuid AND organization_id = {org_id} AND accepted_at IS NULL"
    )
    .delete()
    .await?;
    Ok(Json(json!({ "ok": true })))
}

/// The membership of user `pid` in an organization the person administers: its organization and user IDs. A
/// membership the forge decides can't be changed here.
async fn managed(user: &User, org: &str, pid: &str) -> laravel::Result<(i64, i64)> {
    let (org_id, _) = admin_org(user, org, "manage members").await?;
    let pid = uuid(pid)?;
    let row = db::query!(
        "SELECT m.user_id, m.source FROM memberships m JOIN users u ON u.id = m.user_id \
         WHERE m.organization_id = {org_id} AND u.pid = {pid}::uuid"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    let source: String = row.try_get("source")?;
    if let Some(forge) = ForgeKind::parse(&source) {
        return Err(laravel::abort_with(
            422,
            format!("this access comes from {}: change their permission on the repository there", forge.label()),
        ));
    }
    Ok((org_id, row.try_get("user_id")?))
}

/// Change (`Some(role)`) or remove (`None`) a membership, unless that would leave the organization without an admin.
/// The admin memberships are locked first, so two admins demoting or removing each other at once can't both succeed.
/// `false` when it would leave no admin.
async fn change_member(org_id: i64, member: i64, role: Option<Role>) -> laravel::Result<bool> {
    db::transaction(async |tx| {
        let admins = db::query!(
            tx,
            "SELECT user_id FROM memberships WHERE organization_id = {org_id} AND role = 'admin' FOR UPDATE"
        )
        .select()
        .await?;
        let others = admins.iter().filter(|r| r.try_get::<i64>("user_id").is_ok_and(|id| id != member)).count();
        if role != Some(Role::Admin) && others == 0 {
            return Ok(false);
        }
        match role {
            Some(role) => {
                let role_name = role.as_str();
                db::query!(
                    tx,
                    "UPDATE memberships SET role = {role_name}, updated_at = now() \
                     WHERE organization_id = {org_id} AND user_id = {member}"
                )
                .update()
                .await?;
            }
            None => {
                db::query!(tx, "DELETE FROM memberships WHERE organization_id = {org_id} AND user_id = {member}")
                    .delete()
                    .await?;
            }
        }
        Ok(true)
    })
    .await
}

#[laravel::input]
#[validate(authenticated)]
pub struct MemberInput {
    #[validate(required)]
    role: String,
}

/// `PATCH /api/ui/orgs/{org}/members/{id}` (admins): change a member's role. The organization keeps an admin.
pub async fn update_member(
    Authenticated(user): Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
    Valid(p): Valid<MemberInput>,
) -> laravel::Result<Json<Value>> {
    let role = Role::parse(&p.role).ok_or_else(|| laravel::abort_with(422, "role is admin, member or read"))?;
    let (org_id, member) = managed(&user, &org, &id).await?;
    if !change_member(org_id, member, Some(role)).await? {
        return Err(laravel::abort_with(422, "the organization needs another admin first"));
    }
    Ok(Json(json!({ "members": members_json(org_id, true).await? })))
}

/// `DELETE /api/ui/orgs/{org}/members/{id}` (admins): remove a member, who's told unless they removed themselves.
/// The organization keeps an admin.
pub async fn remove_member(
    Authenticated(user): Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
) -> laravel::Result<Json<Value>> {
    let (org_id, member) = managed(&user, &org, &id).await?;
    if !change_member(org_id, member, None).await? {
        return Err(laravel::abort_with(422, "the organization needs another admin first"));
    }
    if member != user.id {
        MembershipChanged::now(org_id, member, None).dispatch().await?;
    }
    Ok(Json(json!({ "members": members_json(org_id, true).await? })))
}

/// `POST /api/ui/orgs/{org}/leave` (any member): leave the organization. Refused for the person's own organization
/// (made at sign-up), for access the forge decides (it would come back at their next sign-in), and for its last admin.
pub async fn leave(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
) -> laravel::Result<Json<Value>> {
    let (org_id, _, _) = org_role(&user, &org).await?;
    let user_id = user.id;
    let row = db::query!(
        "SELECT m.source, u.personal_organization_id = {org_id} AS personal FROM memberships m \
         JOIN users u ON u.id = m.user_id WHERE m.organization_id = {org_id} AND m.user_id = {user_id}"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    if row.try_get::<Option<bool>>("personal")?.unwrap_or(false) {
        return Err(laravel::abort_with(422, "this is your own organization: you can't leave it"));
    }
    if let Some(forge) = ForgeKind::parse(&row.try_get::<String>("source")?) {
        return Err(laravel::abort_with(
            422,
            format!("your access comes from {}: it follows your permission on the repository there", forge.label()),
        ));
    }
    if !change_member(org_id, user_id, None).await? {
        return Err(laravel::abort_with(422, "the organization needs another admin first"));
    }
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_invitees() {
        assert_eq!(Invitee::parse(" Ann@Example.com "), Ok(Invitee::Email("ann@example.com".into())));
        assert_eq!(Invitee::parse("@octo-cat"), Ok(Invitee::Login(ForgeKind::Github, "octo-cat".into())));
        assert_eq!(Invitee::parse("octocat"), Ok(Invitee::Login(ForgeKind::Github, "octocat".into())));
        for bad in ["", "@", "a@b", "two words", "-x", "a b@c.com"] {
            assert!(Invitee::parse(bad).is_err(), "{bad}");
        }
    }
}
