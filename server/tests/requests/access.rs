//! Access follows the forge: a forge sign-in's repository permissions become memberships (admin, member, read),
//! losing them removes the membership, invitations and staff grants are never touched by the forge, read-only members
//! can't change anything, and a signed-in user can link another forge identity. The forge's side comes from dev
//! login's `forge` field, which runs the same code as a real callback.

use loco_rs::testing::prelude::*;
use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, Set};
use serial_test::serial;
use visualci_server::{
    access,
    app::App,
    forge::{ForgeKind, Identity, SignIn},
    models::{
        _entities::users,
        memberships::{self, Role},
        organizations, projects,
    },
};

fn cookies(response: &axum_test::TestResponse) -> String {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .filter(|kv| !kv.ends_with('='))
        .collect::<Vec<_>>()
        .join("; ")
}

struct World {
    org: organizations::Model,
    repo: String,
    admin_jar: String,
    admin_email: String,
}

/// An organization (made by a dev-login admin) whose project is linked to a GitHub repository the app is installed on.
async fn world(request: &axum_test::TestServer, ctx: &loco_rs::prelude::AppContext) -> World {
    let tag = &uuid::Uuid::new_v4().to_string()[..8];
    let email = format!("admin-{tag}@example.com");
    let login = request.post("/auth/dev-login").json(&serde_json::json!({ "email": email })).await;
    let admin_jar = cookies(&login);
    let admin = visualci_server::models::users::Model::find_by_email(&ctx.db, &email).await.unwrap();
    let org = organizations::Model::create_with_admin(&ctx.db, &format!("acme-{tag}"), "Acme", admin.id).await.unwrap();
    let project = projects::Model::create(&ctx.db, org.id, "web", "Web").await.unwrap();
    let repo = format!("https://github.com/acme-{tag}/web");
    let mut a = project.into_active_model();
    a.forge = Set(Some("github".into()));
    a.repository_url = Set(Some(repo.clone()));
    a.forge_installation = Set(Some("5".into()));
    a.update(&ctx.db).await.unwrap();
    World { org, repo, admin_jar, admin_email: email }
}

/// Sign in as a GitHub identity that can reach `repositories` (`[(url, permission)]`).
async fn github_sign_in(
    request: &axum_test::TestServer,
    jar: Option<&str>,
    email: &str,
    id: &str,
    login: &str,
    repositories: &[(&str, &str)],
) -> axum_test::TestResponse {
    let mut r = request.post("/auth/dev-login").json(&serde_json::json!({
        "email": email,
        "forge": { "id": id, "login": login, "repositories": repositories },
    }));
    if let Some(jar) = jar {
        r = r.add_header("cookie", jar.to_string());
    }
    r.await
}

async fn membership(ctx: &loco_rs::prelude::AppContext, org: i64, email: &str) -> Option<memberships::Model> {
    use sea_orm::{ColumnTrait, QueryFilter};
    let user = visualci_server::models::users::Model::find_by_email(&ctx.db, email).await.ok()?;
    memberships::Entity::find()
        .filter(memberships::memberships::Column::OrganizationId.eq(org))
        .filter(memberships::memberships::Column::UserId.eq(user.id))
        .one(&ctx.db)
        .await
        .unwrap()
}

#[tokio::test]
#[serial]
async fn repository_permission_sets_the_role_and_losing_it_removes_the_membership() {
    request::<App, _, _>(|request, ctx| async move {
        let w = world(&request, &ctx).await;
        let tag = uuid::Uuid::new_v4().to_string();
        let email = format!("bob-{tag}@example.com");
        let id = format!("gh-{tag}");

        // Write on the linked repository: a member, from GitHub, checked just now.
        let r = github_sign_in(&request, None, &email, &id, "bob", &[(&w.repo, "write")]).await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        let bob_jar = cookies(&r);
        let m = membership(&ctx, w.org.id, &email).await.expect("a membership");
        assert_eq!((m.role(), m.source.as_str()), (Role::Member, "github"));
        assert!(m.synced_at.is_some());

        // The organization lists Bob with where his access came from.
        let org: serde_json::Value =
            request.get(&format!("/api/ui/orgs/{}", w.org.slug)).add_header("cookie", bob_jar.clone()).await.json();
        assert_eq!(org["role"], "member");
        // By login: members see each other's names and logins, not email addresses.
        let bob = org["members"].as_array().unwrap().iter().find(|m| m["login"] == "bob").unwrap().clone();
        assert!(bob["email"].is_null(), "{bob}");
        assert_eq!((bob["role"].as_str(), bob["source"].as_str()), (Some("member"), Some("github")));
        assert_eq!(bob["identities"][0]["login"], "bob");
        assert_eq!(org["invitations"], serde_json::json!([]), "only admins see invitations");

        // Maintain: admin. Read: read-only.
        github_sign_in(&request, None, &email, &id, "bob", &[(&w.repo, "maintain")]).await;
        assert_eq!(membership(&ctx, w.org.id, &email).await.unwrap().role(), Role::Admin);
        github_sign_in(&request, None, &email, &id, "bob", &[(&w.repo, "read")]).await;
        assert_eq!(membership(&ctx, w.org.id, &email).await.unwrap().role(), Role::Read);

        // Read-only can look but not review, change settings or make tokens.
        let base = format!("/api/ui/orgs/{}/projects/web", w.org.slug);
        let r = request.get(&base).add_header("cookie", bob_jar.clone()).await;
        assert_eq!(r.status_code(), 200);
        let r =
            request.patch(&base).add_header("cookie", bob_jar.clone()).json(&serde_json::json!({ "dpi": 100 })).await;
        assert_eq!(r.status_code(), 403, "{}", r.text());
        assert!(r.text().contains("only an admin"), "{}", r.text());
        let r = request
            .post(&format!("{base}/tokens"))
            .add_header("cookie", bob_jar.clone())
            .json(&serde_json::json!({ "name": "x" }))
            .await;
        assert_eq!(r.status_code(), 403);
        let r = request
            .post(&format!("{base}/builds/1/review"))
            .add_header("cookie", bob_jar.clone())
            .json(&serde_json::json!({ "action": "approve" }))
            .await;
        assert_eq!(r.status_code(), 403, "{}", r.text());

        // A repository of no linked project gives nothing; losing the permission removes the membership.
        github_sign_in(&request, None, &email, &id, "bob", &[("https://github.com/someone/else", "admin")]).await;
        assert!(membership(&ctx, w.org.id, &email).await.is_none());

        // An admin can't change or remove access that comes from GitHub.
        github_sign_in(&request, None, &email, &id, "bob", &[(&w.repo, "write")]).await;
        let pid = users::Entity::find_by_id(membership(&ctx, w.org.id, &email).await.unwrap().user_id)
            .one(&ctx.db)
            .await
            .unwrap()
            .unwrap()
            .pid;
        let r = request
            .patch(&format!("/api/ui/orgs/{}/members/{pid}", w.org.slug))
            .add_header("cookie", w.admin_jar.clone())
            .json(&serde_json::json!({ "role": "admin" }))
            .await;
        assert_eq!(r.status_code(), 400);
        assert!(r.text().contains("comes from GitHub"), "{}", r.text());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_forge_never_overrides_staff_or_invited_access() {
    request::<App, _, _>(|request, ctx| async move {
        let w = world(&request, &ctx).await;
        let tag = uuid::Uuid::new_v4().to_string();
        let email = format!("dee-{tag}@example.com");
        let id = format!("gh-{tag}");
        github_sign_in(&request, None, &email, &id, "dee", &[]).await;
        let user = visualci_server::models::users::Model::find_by_email(&ctx.db, &email).await.unwrap();
        memberships::Model::grant(&ctx.db, w.org.id, user.id, Role::Admin, memberships::STAFF).await.unwrap();

        // Read on GitHub, or nothing at all: the staff grant stays as it was.
        github_sign_in(&request, None, &email, &id, "dee", &[(&w.repo, "read")]).await;
        let m = membership(&ctx, w.org.id, &email).await.unwrap();
        assert_eq!((m.role(), m.source.as_str()), (Role::Admin, "staff"));
        github_sign_in(&request, None, &email, &id, "dee", &[]).await;
        assert!(membership(&ctx, w.org.id, &email).await.is_some());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn invitations_by_email_and_by_login_are_accepted_at_sign_in() {
    request::<App, _, _>(|request, ctx| async move {
        let w = world(&request, &ctx).await;
        let tag = uuid::Uuid::new_v4().to_string();
        let carol = format!("carol-{tag}@example.com");
        let dave_login = format!("dave-{}", &tag[..8]);
        let invite = |invitee: String, role: &str| {
            request
                .post(&format!("/api/ui/orgs/{}/invitations", w.org.slug))
                .add_header("cookie", w.admin_jar.clone())
                .json(&serde_json::json!({ "invitee": invitee, "role": role }))
        };
        let r = invite(carol.to_uppercase(), "read").await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        let r = invite(format!("@{dave_login}"), "member").await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        assert_eq!(r.json::<serde_json::Value>()["invitee"], format!("@{dave_login} (GitHub)"));
        let r = invite("not an address".into(), "member").await;
        assert_eq!(r.status_code(), 400);

        // Admins see the pending invitations.
        let org: serde_json::Value =
            request.get(&format!("/api/ui/orgs/{}", w.org.slug)).add_header("cookie", w.admin_jar.clone()).await.json();
        assert_eq!(org["invitations"].as_array().unwrap().len(), 2, "{org}");

        // Carol signs in with that email (any sign-in); Dave with GitHub as that login, under another address. Neither
        // joins until they accept: the invitation waits on their side.
        let carol_jar = cookies(&request.post("/auth/dev-login").json(&serde_json::json!({ "email": carol })).await);
        assert!(membership(&ctx, w.org.id, &carol).await.is_none(), "not until carol accepts");
        let accept = |jar: String| {
            let request = &request;
            async move {
                let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", jar.clone()).await.json();
                let invitation = me["invitations"][0]["id"].as_str().expect("an invitation waits").to_string();
                let r =
                    request.post(&format!("/api/ui/invitations/{invitation}/accept")).add_header("cookie", jar).await;
                assert_eq!(r.status_code(), 200, "{}", r.text());
            }
        };
        accept(carol_jar).await;
        let m = membership(&ctx, w.org.id, &carol).await.expect("carol joined");
        assert_eq!((m.role(), m.source.as_str()), (Role::Read, "invite"));
        let dave = format!("dave-{tag}@example.com");
        let dave_jar = cookies(&github_sign_in(&request, None, &dave, &format!("gh-{tag}"), &dave_login, &[]).await);
        assert!(membership(&ctx, w.org.id, &dave).await.is_none(), "not until dave accepts");
        accept(dave_jar).await;
        let m = membership(&ctx, w.org.id, &dave).await.expect("dave joined");
        assert_eq!((m.role(), m.source.as_str()), (Role::Member, "invite"));
        let org: serde_json::Value =
            request.get(&format!("/api/ui/orgs/{}", w.org.slug)).add_header("cookie", w.admin_jar.clone()).await.json();
        assert_eq!(org["invitations"], serde_json::json!([]));

        // An admin changes an invited member's role and removes them; the last admin can't be demoted.
        let carol_pid = visualci_server::models::users::Model::find_by_email(&ctx.db, &carol).await.unwrap().pid;
        let r = request
            .patch(&format!("/api/ui/orgs/{}/members/{carol_pid}", w.org.slug))
            .add_header("cookie", w.admin_jar.clone())
            .json(&serde_json::json!({ "role": "member" }))
            .await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        assert_eq!(membership(&ctx, w.org.id, &carol).await.unwrap().role(), Role::Member);
        let r = request
            .delete(&format!("/api/ui/orgs/{}/members/{carol_pid}", w.org.slug))
            .add_header("cookie", w.admin_jar.clone())
            .await;
        assert_eq!(r.status_code(), 200);
        assert!(membership(&ctx, w.org.id, &carol).await.is_none());
        let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", w.admin_jar.clone()).await.json();
        let admin_email = me["user"]["email"].as_str().unwrap().to_string();
        let admin_pid = visualci_server::models::users::Model::find_by_email(&ctx.db, &admin_email).await.unwrap().pid;
        let r = request
            .patch(&format!("/api/ui/orgs/{}/members/{admin_pid}", w.org.slug))
            .add_header("cookie", w.admin_jar.clone())
            .json(&serde_json::json!({ "role": "read" }))
            .await;
        assert_eq!(r.status_code(), 400);
        assert!(r.text().contains("another admin"), "{}", r.text());

        // Members can't invite.
        let dave_jar = cookies(&github_sign_in(&request, None, &dave, &format!("gh-{tag}"), &dave_login, &[]).await);
        let r = request
            .post(&format!("/api/ui/orgs/{}/invitations", w.org.slug))
            .add_header("cookie", dave_jar)
            .json(&serde_json::json!({ "invitee": "x@example.com", "role": "read" }))
            .await;
        assert_eq!(r.status_code(), 403);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_signed_in_user_links_more_identities_and_one_identity_belongs_to_one_user() {
    request::<App, _, _>(|request, ctx| async move {
        let tag = uuid::Uuid::new_v4().to_string();
        let email = format!("erin-{tag}@example.com");
        let r = github_sign_in(&request, None, &email, &format!("a-{tag}"), "erin", &[]).await;
        let jar = cookies(&r);
        let r = github_sign_in(&request, Some(&jar), "other@example.com", &format!("b-{tag}"), "erin-work", &[]).await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", jar.clone()).await.json();
        assert_eq!(me["user"]["email"], email.as_str());
        assert_eq!(me["user"]["identities"].as_array().unwrap().len(), 2, "{me}");
        assert_eq!(me["user"]["login"], "erin");

        // Someone else can't take an identity that's already linked.
        let other = cookies(
            &request
                .post("/auth/dev-login")
                .json(&serde_json::json!({ "email": format!("f-{tag}@example.com") }))
                .await,
        );
        let r = github_sign_in(&request, Some(&other), "x@example.com", &format!("b-{tag}"), "erin-work", &[]).await;
        assert_eq!(r.status_code(), 400, "{}", r.text());

        // A new GitHub sign-in with a verified address someone already uses is that person.
        let r = github_sign_in(&request, None, &email, &format!("c-{tag}"), "erin-third", &[]).await;
        assert_eq!(r.status_code(), 200);
        let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", cookies(&r)).await.json();
        assert_eq!(me["user"]["identities"].as_array().unwrap().len(), 3, "{me}");
        let _ = ctx;
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_build_from_another_repository_warns_and_an_unlinked_project_suggests_its_ci_repository() {
    request::<App, _, _>(|request, ctx| async move {
        use visualci_server::models::builds;
        let w = world(&request, &ctx).await;
        let project = projects::Model::find_by_slugs(&ctx.db, &w.org.slug, "web").await.unwrap();
        let create = |repo: &str| {
            serde_json::from_value::<builds::CreateParams>(serde_json::json!({
                "commit": "a", "branch": "main",
                "environment_info": { "provider": "github", "repository_url": repo },
            }))
            .unwrap()
        };
        let other = builds::Model::create(&ctx.db, &project, &create("https://github.com/someone/else")).await.unwrap();
        let warnings = other.warnings.to_string();
        assert!(warnings.contains("came from https://github.com/someone/else"), "{warnings}");
        let same = builds::Model::create(&ctx.db, &project, &create(&format!("{}.git", w.repo))).await.unwrap();
        assert!(!same.warnings.to_string().contains("came from"), "{}", same.warnings);

        // Unlinked, the project suggests the repository its CI builds come from.
        let unlinked = projects::Model::create(&ctx.db, w.org.id, "docs", "Docs").await.unwrap();
        builds::Model::create(&ctx.db, &unlinked, &create("git@github.com:acme/docs.git")).await.unwrap();
        let p: serde_json::Value = request
            .get(&format!("/api/ui/orgs/{}/projects/docs", w.org.slug))
            .add_header("cookie", w.admin_jar.clone())
            .await
            .json();
        assert_eq!(p["repository_seen_in_ci"], "https://github.com/acme/docs", "{p}");
        assert_eq!(p["role"], "admin");
    })
    .await;
}

/// Any organization's admin can add a self-managed GitLab instance, and the instance says what its accounts' emails
/// are, so those emails prove nothing. A sign-in through one never reaches an existing account by email, never gives
/// a new account the address (where a later GitHub sign-in by its real owner would find it), and never accepts an
/// invitation sent to it.
#[tokio::test]
#[serial]
async fn a_self_managed_instance_can_not_claim_someone_elses_email() {
    request::<App, _, _>(|request, ctx| async move {
        let w = world(&request, &ctx).await;
        let tag = uuid::Uuid::new_v4().to_string();
        let victim = format!("victim-{tag}@example.com");
        request.post("/auth/dev-login").json(&serde_json::json!({ "email": victim })).await;
        let invitee = format!("invitee-{tag}@example.com");
        let r = request
            .post(&format!("/api/ui/orgs/{}/invitations", w.org.slug))
            .add_header("cookie", w.admin_jar.clone())
            .json(&serde_json::json!({ "invitee": invitee, "role": "admin" }))
            .await;
        assert_eq!(r.status_code(), 200, "{}", r.text());

        let sign_in = SignIn {
            identity: Identity {
                forge: ForgeKind::Gitlab,
                id: format!("1-{tag}"),
                login: "mallory".into(),
                name: None,
                avatar_url: None,
                verified_emails: vec![victim.clone(), invitee.clone()],
                site: "https://git.attacker.example".into(),
            },
            repositories: vec![],
        };
        let (user, created) = access::user_for_sign_in(&ctx.db, &sign_in, None).await.unwrap();
        assert!(created, "a new account, not the victim's");
        assert_ne!(user.email.to_lowercase(), victim);
        assert_ne!(user.email.to_lowercase(), invitee);
        assert!(user.email_verified_at.is_none());
        let settings = visualci_server::settings::Settings::from_context(&ctx).unwrap();
        access::after_sign_in(&ctx.db, &settings, &user, &sign_in).await.unwrap();
        assert!(membership(&ctx, w.org.id, &user.email).await.is_none(), "the invitation stays pending");
    })
    .await;
}

/// Accounts come only from a forge sign-in. Loco's generated password routes (register, login, forgot, reset, magic
/// link) aren't served: with them, anyone could make an account for an address they don't own before its owner signs
/// up with a forge, and then log in to the account the owner's sign-in attached to.
#[tokio::test]
#[serial]
async fn there_is_no_password_sign_up_or_login() {
    request::<App, _, _>(|request, ctx| async move {
        let email = format!("squatted-{}@example.com", uuid::Uuid::new_v4());
        let body = serde_json::json!({ "email": email, "password": "hunter22", "name": "x" });
        for path in
            ["/api/auth/register", "/api/auth/login", "/api/auth/forgot", "/api/auth/reset", "/api/auth/magic-link"]
        {
            let r = request.post(path).json(&body).await;
            assert!(!r.status_code().is_success(), "{path}: {}", r.status_code());
        }
        assert!(
            visualci_server::models::users::Model::find_by_email(&ctx.db, &email).await.is_err(),
            "no account made"
        );
    })
    .await;
}

/// An invitation adds someone or raises their role, never lowers it: the only admin inviting their own address as
/// read-only keeps the organization's admin.
#[tokio::test]
#[serial]
async fn an_invitation_never_lowers_a_role() {
    request::<App, _, _>(|request, ctx| async move {
        let w = world(&request, &ctx).await;
        let r = request
            .post(&format!("/api/ui/orgs/{}/invitations", w.org.slug))
            .add_header("cookie", w.admin_jar.clone())
            .json(&serde_json::json!({ "invitee": w.admin_email, "role": "read" }))
            .await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", w.admin_jar.clone()).await.json();
        let invitation = me["invitations"][0]["id"].as_str().unwrap().to_string();
        let r = request
            .post(&format!("/api/ui/invitations/{invitation}/accept"))
            .add_header("cookie", w.admin_jar.clone())
            .await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        assert_eq!(membership(&ctx, w.org.id, &w.admin_email).await.unwrap().role(), Role::Admin);
    })
    .await;
}

/// Creating organizations and sending invitations are limited: five new organizations a day per person (their own at
/// sign-up aside), names of at most 100 characters, and three invitation emails a day to one address, so inviting,
/// withdrawing and inviting again can't send mail without end.
#[tokio::test]
#[serial]
async fn organizations_and_invitations_are_rate_limited() {
    request::<App, _, _>(|request, _ctx| async move {
        let tag = &uuid::Uuid::new_v4().to_string()[..8];
        let jar = cookies(
            &request
                .post("/auth/dev-login")
                .json(&serde_json::json!({ "email": format!("maker-{tag}@example.com") }))
                .await,
        );
        let create = |n: usize, name: String| {
            let (request, jar) = (&request, jar.clone());
            async move {
                request
                    .post("/api/ui/orgs")
                    .add_header("cookie", jar)
                    .json(&serde_json::json!({ "slug": format!("rl-{tag}-{n}"), "name": name }))
                    .await
            }
        };
        assert_eq!(create(0, "x".repeat(101)).await.status_code(), 400, "a name over 100 characters");
        for n in 1..=5 {
            let r = create(n, format!("Org {n}")).await;
            assert_eq!(r.status_code(), 200, "{n}: {}", r.text());
        }
        let r = create(6, "One too many".into()).await;
        assert_eq!(r.status_code(), 400);
        assert!(r.text().contains("the limit"), "{}", r.text());

        // Invite, withdraw, invite again: the fourth email to one address in a day is refused.
        let org = format!("rl-{tag}-1");
        let invitee = format!("someone-{tag}@example.com");
        for round in 1..=4 {
            let r = request
                .post(&format!("/api/ui/orgs/{org}/invitations"))
                .add_header("cookie", jar.clone())
                .json(&serde_json::json!({ "invitee": invitee, "role": "read" }))
                .await;
            if round == 4 {
                assert_eq!(r.status_code(), 400, "{}", r.text());
                assert!(r.text().contains("too often"), "{}", r.text());
                break;
            }
            assert_eq!(r.status_code(), 200, "{round}: {}", r.text());
            let id = r.json::<serde_json::Value>()["id"].as_str().unwrap().to_string();
            let gone =
                request.delete(&format!("/api/ui/orgs/{org}/invitations/{id}")).add_header("cookie", jar.clone()).await;
            assert_eq!(gone.status_code(), 200, "{}", gone.text());
        }
    })
    .await;
}

/// The hourly sync rechecks that whoever linked a repository still maintains it: a linker who's gone from the forge
/// (no identity there any more) loses the link, and the project says why; a project linked before VisualCI recorded
/// its linker is left alone.
#[tokio::test]
#[serial]
async fn a_link_whose_linker_lost_access_is_removed() {
    request::<App, _, _>(|request, ctx| async move {
        let w = world(&request, &ctx).await;
        let settings = visualci_server::settings::Settings::from_context(&ctx).unwrap();
        let forge = visualci_server::forge::Forge::all(&settings)
            .into_iter()
            .find(|f| f.kind() == ForgeKind::Github)
            .expect("GitHub is configured in tests");
        let project = projects::Model::find_by_slugs(&ctx.db, &w.org.slug, "web").await.unwrap();
        assert!(project.linked_by.is_none());
        assert_eq!(access::recheck_links(&ctx.db, &settings, &forge).await.unwrap(), 0, "no linker recorded: kept");

        // Linked by the admin, who has no GitHub identity: they can't be shown to maintain it.
        let admin = visualci_server::models::users::Model::find_by_email(&ctx.db, &w.admin_email).await.unwrap();
        let mut a = project.into_active_model();
        a.linked_by = Set(Some(admin.id));
        let project = a.update(&ctx.db).await.unwrap();
        assert!(access::recheck_links(&ctx.db, &settings, &forge).await.unwrap() >= 1);
        let project = projects::Model::find_by_id(&ctx.db, project.id).await.unwrap();
        assert!(project.forge_installation.is_none(), "unlinked");
        assert!(project.notice.as_deref().is_some_and(|n| n.contains("no longer maintains")), "{:?}", project.notice);
    })
    .await;
}

/// An invitation to someone who already has an account doesn't add them: it waits for them to accept or decline it,
/// they're emailed, nobody else can accept it, and declining withdraws it. Only admins see members' email addresses.
#[tokio::test]
#[serial]
async fn an_existing_user_accepts_or_declines_an_invitation_and_only_admins_see_emails() {
    request::<App, _, _>(|request, ctx| async move {
        let w = world(&request, &ctx).await;
        let tag = uuid::Uuid::new_v4().to_string();
        let erin = format!("erin-{tag}@example.com");
        let erin_jar = cookies(&request.post("/auth/dev-login").json(&serde_json::json!({ "email": erin })).await);
        let invite = |role: &str| {
            request
                .post(&format!("/api/ui/orgs/{}/invitations", w.org.slug))
                .add_header("cookie", w.admin_jar.clone())
                .json(&serde_json::json!({ "invitee": erin, "role": role }))
        };
        assert_eq!(invite("read").await.status_code(), 200);
        assert!(membership(&ctx, w.org.id, &erin).await.is_none(), "not added without saying so");
        let emailed: Vec<String> = {
            use sea_orm::ConnectionTrait;
            ctx.db
                .query_all_raw(sea_orm::Statement::from_sql_and_values(
                    sea_orm::DbBackend::Postgres,
                    "SELECT recipient FROM emails WHERE organization_id = $1 AND kind = 'invited'",
                    [w.org.id.into()],
                ))
                .await
                .unwrap()
                .iter()
                .map(|r| r.try_get("", "recipient").unwrap())
                .collect()
        };
        assert!(emailed.contains(&erin), "erin is emailed about it");

        let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", erin_jar.clone()).await.json();
        assert_eq!(me["invitations"][0]["organization"]["slug"], w.org.slug, "{me}");
        let id = me["invitations"][0]["id"].as_str().unwrap().to_string();
        // Someone else can't accept it.
        let other = cookies(
            &request
                .post("/auth/dev-login")
                .json(&serde_json::json!({ "email": format!("x-{tag}@example.com") }))
                .await,
        );
        assert_eq!(
            request.post(&format!("/api/ui/invitations/{id}/accept")).add_header("cookie", other).await.status_code(),
            404
        );
        // Declining withdraws it.
        let r = request.post(&format!("/api/ui/invitations/{id}/decline")).add_header("cookie", erin_jar.clone()).await;
        assert_eq!(r.status_code(), 200);
        let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", erin_jar.clone()).await.json();
        assert_eq!(me["invitations"], serde_json::json!([]));
        assert!(membership(&ctx, w.org.id, &erin).await.is_none());

        // Invited again and accepted: a read-only member sees names and logins, not email addresses; the admin does.
        assert_eq!(invite("read").await.status_code(), 200);
        let me: serde_json::Value = request.get("/api/ui/me").add_header("cookie", erin_jar.clone()).await.json();
        let id = me["invitations"][0]["id"].as_str().unwrap().to_string();
        request.post(&format!("/api/ui/invitations/{id}/accept")).add_header("cookie", erin_jar.clone()).await;
        let seen: serde_json::Value =
            request.get(&format!("/api/ui/orgs/{}", w.org.slug)).add_header("cookie", erin_jar).await.json();
        assert!(seen["members"].as_array().unwrap().iter().all(|m| m["email"].is_null()), "{seen}");
        let admin: serde_json::Value =
            request.get(&format!("/api/ui/orgs/{}", w.org.slug)).add_header("cookie", w.admin_jar.clone()).await.json();
        assert!(admin["members"].as_array().unwrap().iter().all(|m| m["email"].is_string()), "{admin}");
    })
    .await;
}

/// Links follow the forge's permanent repository ID: a renamed repository is still the same one, a new repository that
/// takes the old name isn't, and a link whose ID isn't known yet still matches by URL (sc-8728).
#[tokio::test]
#[serial]
async fn links_follow_the_repository_id_through_a_rename() {
    request::<App, _, _>(|request, ctx| async move {
        use visualci_server::{access, forge::Repository};
        let w = world(&request, &ctx).await;
        let project = projects::Model::find_by_slugs(&ctx.db, &w.org.slug, "web").await.unwrap();
        let tag = &uuid::Uuid::new_v4().to_string()[..8];
        let id = format!("9{}", u32::from_str_radix(&tag[..6], 16).unwrap());
        let mut a = project.into_active_model();
        a.repository_id = Set(Some(id.clone()));
        let project = a.update(&ctx.db).await.unwrap();

        let path = w.repo.trim_start_matches("https://github.com/");
        let renamed = Repository::parse(&format!("{path}-renamed")).unwrap().with_id(Some(id.clone()));
        let found = access::linked(&ctx.db, &renamed).await.unwrap();
        assert!(found.iter().any(|p| p.id == project.id), "renamed, same ID: still linked");
        let impostor = Repository::parse(path).unwrap().with_id(Some(format!("{id}0")));
        let found = access::linked(&ctx.db, &impostor).await.unwrap();
        assert!(found.iter().all(|p| p.id != project.id), "the old name, another repository: not linked");

        // A link from before the ID was stored matches by URL until the sync fills it in.
        let mut a = project.into_active_model();
        a.repository_id = Set(None);
        let project = a.update(&ctx.db).await.unwrap();
        let by_url = Repository::parse(path).unwrap().with_id(Some(format!("{id}1")));
        assert!(access::linked(&ctx.db, &by_url).await.unwrap().iter().any(|p| p.id == project.id));
    })
    .await;
}

/// A repository belongs to one organization: another organization's link is found and refused, naming the
/// organization that has it, and a maintainer can move it, which unlinks the other organization's project with a
/// notice and emails its admins. Projects in the same organization may share it (sc-8728).
#[tokio::test]
#[serial]
async fn a_repository_belongs_to_one_organization_and_its_link_can_move() {
    request::<App, _, _>(|request, ctx| async move {
        use visualci_server::{access, forge::Repository};
        let w = world(&request, &ctx).await;
        let repository = Repository::parse(w.repo.trim_start_matches("https://github.com/")).unwrap();
        // Another project of the same organization: fine.
        assert!(access::linked_elsewhere(&ctx.db, &repository, w.org.id).await.unwrap().is_empty());

        let tag = &uuid::Uuid::new_v4().to_string()[..8];
        let email = format!("mover-{tag}@example.com");
        request.post("/auth/dev-login").json(&serde_json::json!({ "email": email })).await;
        let mover = visualci_server::models::users::Model::find_by_email(&ctx.db, &email).await.unwrap();
        let other =
            organizations::Model::create_with_admin(&ctx.db, &format!("other-{tag}"), "Other", mover.id).await.unwrap();
        let elsewhere = access::linked_elsewhere(&ctx.db, &repository, other.id).await.unwrap();
        assert_eq!(elsewhere.len(), 1);
        let message = access::linked_elsewhere_message(&ctx.db, &repository, &elsewhere).await.unwrap();
        assert!(
            message.contains(&format!("is linked to Acme ({})", w.org.slug)) && message.contains("Move it here"),
            "{message}"
        );

        access::move_links_here(&ctx, elsewhere, &repository, other.id, &mover).await.unwrap();
        let old = projects::Model::find_by_slugs(&ctx.db, &w.org.slug, "web").await.unwrap();
        assert!(old.repository_url.is_none() && old.forge_installation.is_none(), "unlinked");
        assert!(old.notice.as_deref().is_some_and(|n| n.contains("moved") && n.contains("Other")), "{:?}", old.notice);
        let emailed: Vec<String> = {
            use sea_orm::ConnectionTrait;
            ctx.db
                .query_all_raw(sea_orm::Statement::from_sql_and_values(
                    sea_orm::DbBackend::Postgres,
                    "SELECT recipient FROM emails WHERE organization_id = $1 AND kind = 'repository_moved'",
                    [w.org.id.into()],
                ))
                .await
                .unwrap()
                .iter()
                .map(|r| r.try_get("", "recipient").unwrap())
                .collect()
        };
        assert!(emailed.contains(&w.admin_email), "the old organization's admin is told: {emailed:?}");
    })
    .await;
}
