//! Repositories and open source projects (sc-8619): which projects count (the forge's answer about the repository,
//! the project public here, not withdrawn), only a project with a public repository can be public, a repository gone
//! private makes its project private, the once-a-day checks spread over the day, the organization's monthly open
//! source pool that their builds use before the plan, falling back to the plan when the pool runs out. No call
//! reaches GitHub: the forge is a stand-in.

use loco_rs::prelude::*;
use loco_rs::testing::prelude::request;
use serial_test::serial;
use visualci_server::{
    app::App,
    forge::{Repository, Visibility},
    models::{
        organizations::{self, OPEN_SOURCE_POOL, Spender},
        projects, users,
    },
    open_source,
};

/// Link a project to `github.com/acme/<slug>` through installation 1, public on VisualCI.
async fn link(db: &DatabaseConnection, project: projects::Model) -> projects::Model {
    let slug = project.slug.clone();
    let mut a = project.into_active_model();
    a.forge = Set(Some("github".to_string()));
    a.repository_url = Set(Some(format!("https://github.com/acme/{slug}")));
    a.forge_installation = Set(Some("1".to_string()));
    a.public = Set(true);
    a.update(db).await.unwrap()
}

/// The forge's answer about every repository.
fn answer(
    v: Result<Option<Visibility>>,
) -> impl FnOnce(Repository, String) -> std::future::Ready<Result<Option<Visibility>>> {
    move |_, _| std::future::ready(v)
}

fn repo(public: bool, licence: Option<&str>) -> Result<Option<Visibility>> {
    Ok(Some(Visibility { id: None, public, licence: licence.map(str::to_string) }))
}

async fn new_org(request: &axum_test::TestServer, ctx: &AppContext) -> organizations::Model {
    let email = format!("{}@example.com", uuid::Uuid::new_v4());
    request.post("/auth/dev-login").json(&serde_json::json!({ "email": email })).await;
    let user = users::Model::find_by_email(&ctx.db, &email).await.unwrap();
    organizations::Model::for_user(&ctx.db, user.id).await.unwrap().remove(0)
}

#[tokio::test]
#[serial]
async fn the_forge_decides_which_projects_are_open_source() {
    request::<App, _, _>(|request, ctx| async move {
        let org = new_org(&request, &ctx).await;
        let unlinked = projects::Model::find_by_slugs(&ctx.db, &org.slug, "default").await.unwrap();
        let status = open_source::check_with(&unlinked, answer(repo(true, Some("MIT")))).await.unwrap();
        assert!(!status.open_source);
        assert_eq!(status.note, "It isn't linked to a repository.");

        let web = link(&ctx.db, unlinked).await;
        for (v, open, note) in [
            (repo(true, Some("MIT")), true, "Public, MIT."),
            (repo(true, Some("GPL-3.0")), true, "Public, GPL-3.0."),
            (repo(false, Some("MIT")), false, "Its repository is private."),
            (repo(true, Some("NOASSERTION")), false, "Its forge can't tell which licence its repository has."),
            (repo(true, Some("BUSL-1.1")), false, "Its licence (BUSL-1.1) isn't OSI-approved."),
            (repo(true, None), false, "Its repository has no licence its forge recognises."),
            (Ok(None), false, "VisualCI can't see its repository."),
        ] {
            let status = open_source::check_with(&web, answer(v)).await.unwrap();
            assert_eq!((status.open_source, status.note.as_str()), (open, note));
        }
        // A forge that doesn't answer: no verdict, nothing changes.
        assert!(open_source::check_with(&web, answer(Err(Error::string("timeout")))).await.is_none());

        // Recorded: open source, and it counts while it's public here.
        let ok = open_source::check_with(&web, answer(repo(true, Some("MIT")))).await;
        let web = open_source::apply(&ctx.db, web, ok).await.unwrap();
        assert!(web.open_source && projects::counts_as_open_source(&web));
        let unsure = open_source::apply(&ctx.db, web, None).await.unwrap();
        assert!(unsure.open_source, "an unanswered check keeps it");
        let mut private_here = unsure.clone().into_active_model();
        private_here.public = Set(false);
        let private_here = private_here.update(&ctx.db).await.unwrap();
        assert!(!projects::counts_as_open_source(&private_here), "a project hidden on VisualCI doesn't use the pool");
        let mut back = private_here.into_active_model();
        back.public = Set(true);
        let web = back.update(&ctx.db).await.unwrap();

        // The licence changes: still public, no longer open source, with a notice on the billing page.
        let busl = open_source::check_with(&web, answer(repo(true, Some("BUSL-1.1")))).await;
        let web = open_source::apply(&ctx.db, web, busl).await.unwrap();
        assert!(web.public && web.repository_public && !web.open_source);
        let org = organizations::Model::find_by_id(&ctx.db, org.id).await.unwrap();
        assert!(org.billing_problem.as_deref().unwrap().contains("default is no longer an open source project"));

        // The repository goes private: the project is made private, with a notice for its members.
        let gone = open_source::check_with(&web, answer(repo(false, Some("MIT")))).await;
        let web = open_source::apply(&ctx.db, web, gone).await.unwrap();
        assert!(!web.public && !web.repository_public && !web.open_source);
        assert_eq!(
            web.notice.as_deref(),
            Some("The repository for default is private now, so its builds are no longer public.")
        );
    })
    .await;
}

#[tokio::test]
#[serial]
async fn open_source_builds_use_the_pool_first_then_the_plan() {
    request::<App, _, _>(|request, ctx| async move {
        let org = new_org(&request, &ctx).await;
        let default = projects::Model::find_by_slugs(&ctx.db, &org.slug, "default").await.unwrap();
        let oss = link(&ctx.db, default).await;
        let oss = open_source::apply(
            &ctx.db,
            oss,
            Some(open_source::Status { repository_public: true, open_source: true, note: "Public, MIT.".into() }),
        )
        .await
        .unwrap();
        let private = projects::Model::create(&ctx.db, org.id, "app", "App").await.unwrap();
        let (oss_spender, private_spender) = (Spender::of(&oss), Spender::of(&private));
        assert!(oss_spender.open_source && !private_spender.open_source);

        // The private project uses the Free plan's 25,000; the open source one doesn't touch them.
        organizations::Model::spend(&ctx.db, org.id, 30_000, "build", None, Some(oss_spender)).await.unwrap();
        organizations::Model::spend(&ctx.db, org.id, 5_000, "build", None, Some(private_spender)).await.unwrap();
        let org = organizations::Model::find_by_id(&ctx.db, org.id).await.unwrap();
        assert_eq!(org.credits_this_month(&ctx.db).await.unwrap(), 5_000);
        let usage = org.usage(&ctx.db).await.unwrap();
        assert_eq!(usage["open_source"]["used"], 30_000);
        assert_eq!(usage["open_source"]["projects"], 1);
        let by_project = org.usage_by_project(&ctx.db).await.unwrap();
        let row = |slug: &str| by_project.iter().find(|r| r["project"] == slug).unwrap().clone();
        assert_eq!(
            (row("default")["credits"].clone(), row("default")["open_source"].clone()),
            (30_000.into(), true.into())
        );
        assert_eq!(row("app")["open_source_credits"], 0);

        // The plan runs out: the private project is out of credits, the open source one isn't.
        organizations::Model::spend(&ctx.db, org.id, 20_000, "build", None, Some(private_spender)).await.unwrap();
        assert!(org.out_of_credits_for(&ctx.db, private_spender).await.unwrap());
        assert!(!org.out_of_credits_for(&ctx.db, oss_spender).await.unwrap());

        // The pool runs out: what it can't cover goes to the plan, and then the open source project is out too.
        let left = OPEN_SOURCE_POOL - 30_000;
        organizations::Model::spend(&ctx.db, org.id, left + 40, "build", None, Some(oss_spender)).await.unwrap();
        let usage = org.usage(&ctx.db).await.unwrap();
        assert_eq!(usage["open_source"]["used"], OPEN_SOURCE_POOL);
        assert_eq!(org.credits_this_month(&ctx.db).await.unwrap(), 25_040);
        assert!(org.out_of_credits_for(&ctx.db, oss_spender).await.unwrap());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn only_a_project_with_a_public_repository_can_be_public() {
    request::<App, _, _>(|request, ctx| async move {
        let org = new_org(&request, &ctx).await;
        let project = projects::Model::find_by_slugs(&ctx.db, &org.slug, "default").await.unwrap();
        let public = || projects::SettingsChange { public: Some(true), ..Default::default() };
        let err = project.clone().change_settings(&ctx.db, public()).await.unwrap_err();
        assert!(err.to_string().contains("only a project linked to a public repository can be public"));

        let mut a = project.into_active_model();
        a.forge = Set(Some("github".to_string()));
        a.repository_url = Set(Some("https://github.com/acme/default".to_string()));
        a.forge_installation = Set(Some("1".to_string()));
        let linked = a.update(&ctx.db).await.unwrap();
        let checked = open_source::check_with(&linked, answer(repo(true, None))).await;
        let linked = open_source::apply(&ctx.db, linked, checked).await.unwrap();
        let made = linked.change_settings(&ctx.db, public()).await.unwrap();
        assert!(made.public && !made.open_source);

        // A notice is dismissed through the settings.
        let mut n = made.into_active_model();
        n.notice = Set(Some("x".into()));
        let noticed = n.update(&ctx.db).await.unwrap();
        let dismissed = noticed
            .change_settings(&ctx.db, projects::SettingsChange { dismiss_notice: Some(true), ..Default::default() })
            .await
            .unwrap();
        assert!(dismissed.notice.is_none());
    })
    .await;
}

#[tokio::test]
#[serial]
async fn each_repository_is_checked_once_a_day_in_an_hour_of_its_own() {
    use chrono::{TimeZone, Timelike};
    request::<App, _, _>(|request, ctx| async move {
        let org = new_org(&request, &ctx).await;
        let default = projects::Model::find_by_slugs(&ctx.db, &org.slug, "default").await.unwrap();
        let p = link(&ctx.db, default).await;
        let ok = open_source::check_with(&p, answer(repo(true, Some("MIT")))).await;
        let p = open_source::apply(&ctx.db, p, ok).await.unwrap();
        let checked = p.repository_checked_at.unwrap().with_timezone(&chrono::Utc);
        let ids = |now| {
            let db = ctx.db.clone();
            async move { open_source::due(&db, now).await.unwrap().into_iter().map(|p| p.id).collect::<Vec<_>>() }
        };
        // Its hour is id % 24 (UTC). Just checked: not due, even in its hour.
        let mine = u32::try_from(p.id % 24).unwrap();
        let in_hour = |days: i64| {
            let day = checked.date_naive() + chrono::Duration::days(days);
            chrono::Utc.from_utc_datetime(&day.and_hms_opt(mine, 30, 0).unwrap())
        };
        let next = if in_hour(0) > checked + chrono::Duration::hours(1) { in_hour(0) } else { in_hour(1) };
        assert!(!ids(checked + chrono::Duration::minutes(30)).await.contains(&p.id));
        // Due in its hour, and in no other hour of that day.
        assert!(ids(next).await.contains(&p.id));
        let other = next - chrono::Duration::hours(2);
        if other > checked + chrono::Duration::hours(1) && other.hour() != mine {
            assert!(!ids(other).await.contains(&p.id));
        }
        // A day and an hour without a check (its hour's sync didn't run): due whatever the hour.
        assert!(ids(checked + chrono::Duration::hours(26)).await.contains(&p.id));
    })
    .await;
}

/// The pool is for github.com and gitlab.com repositories. A self-managed GitLab answers the visibility and licence
/// check itself, and anyone can run one, so its projects never qualify, whatever it says (they can still be public).
#[tokio::test]
#[serial]
async fn a_self_managed_gitlab_project_never_draws_on_the_pool() {
    request::<App, _, _>(|request, ctx| async move {
        let org = new_org(&request, &ctx).await;
        let project = projects::Model::find_by_slugs(&ctx.db, &org.slug, "default").await.unwrap();
        let mut a = project.into_active_model();
        a.forge = Set(Some("gitlab".to_string()));
        a.repository_url = Set(Some("https://git.example.com/acme/app".to_string()));
        a.forge_installation = Set(Some("token".to_string()));
        let project = a.update(&ctx.db).await.unwrap();
        let status = open_source::check_with(&project, answer(repo(true, Some("MIT")))).await.unwrap();
        assert!(!status.open_source, "{status:?}");
        assert!(status.repository_public, "it may still be public");
        assert!(status.note.contains("self-managed"), "{}", status.note);
    })
    .await;
}
