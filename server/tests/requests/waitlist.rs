//! Closed sign-ups: an existing user signs in as before; someone new goes on the waitlist with no account,
//! organization, session or email, and so never reaches an MCP client's consent step or gets a token.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::{app::App, models::users};

/// Turns sign-ups off for one test, and back on when it ends (even when it fails).
struct Closed;

impl Closed {
    fn new() -> Self {
        // SAFETY: the tests here run one at a time (#[serial]), and nothing else reads the environment meanwhile.
        unsafe { std::env::set_var("VISUALCI_WAITLIST", "1") };
        Self
    }
}

impl Drop for Closed {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe { std::env::remove_var("VISUALCI_WAITLIST") };
    }
}

fn sign_in(email: &str, id: &str, login: &str, return_to: Option<&str>) -> serde_json::Value {
    serde_json::json!({ "email": email, "forge": { "id": id, "login": login }, "return_to": return_to })
}

async fn waitlist_rows(ctx: &loco_rs::prelude::AppContext, login: &str) -> Vec<(String, Option<String>)> {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    ctx.db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT source, email FROM waitlist WHERE login = $1",
            [login.into()],
        ))
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.try_get("", "source").unwrap(), r.try_get("", "email").unwrap()))
        .collect()
}

#[tokio::test]
#[serial]
async fn an_existing_user_signs_in_and_someone_new_goes_on_the_waitlist() {
    request::<App, _, _>(|request, ctx| async move {
        let suffix = &uuid::Uuid::new_v4().to_string()[..8];
        let (old_email, old_login) = (format!("old-{suffix}@example.com"), format!("old-{suffix}"));
        // An account made while sign-ups were open
        let r =
            request.post("/auth/dev-login").json(&sign_in(&old_email, &format!("1{suffix}"), &old_login, None)).await;
        assert_eq!(r.status_code(), 200, "{}", r.text());

        let _closed = Closed::new();
        // They still sign in, and nothing goes on the waitlist for them
        let r =
            request.post("/auth/dev-login").json(&sign_in(&old_email, &format!("1{suffix}"), &old_login, None)).await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        assert!(r.text().contains("\"ok\""), "signed in: {}", r.text());
        assert!(waitlist_rows(&ctx, &old_login).await.is_empty());

        // Someone new: the page, a row, and no account or session
        let (new_email, new_login) = (format!("new-{suffix}@example.com"), format!("new-{suffix}"));
        let r =
            request.post("/auth/dev-login").json(&sign_in(&new_email, &format!("2{suffix}"), &new_login, None)).await;
        assert_eq!(r.status_code(), 200, "{}", r.text());
        assert!(
            r.text().contains(&format!("VisualCI opens in about 48 hours. We'll email you at {new_email}.")),
            "{}",
            r.text()
        );
        assert!(r.headers().get("set-cookie").is_none(), "no session");
        assert!(users::Model::find_by_email(&ctx.db, &new_email).await.is_err(), "no account");
        assert_eq!(waitlist_rows(&ctx, &new_login).await, vec![("web".to_string(), Some(new_email.clone()))]);

        // Again, from an MCP client's sign-in: still no account, and the row says where they came from
        let r = request
            .post("/auth/dev-login")
            .json(&sign_in(
                &new_email,
                &format!("2{suffix}"),
                &new_login,
                Some("/oauth/authorize?client_id=claude-test&response_type=code"),
            ))
            .await;
        assert!(r.text().contains("VisualCI opens in about 48 hours"), "{}", r.text());
        assert!(users::Model::find_by_email(&ctx.db, &new_email).await.is_err(), "still no account");
        assert_eq!(waitlist_rows(&ctx, &new_login).await.len(), 1, "one row per person");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn someone_on_the_waitlist_gets_no_mcp_token() {
    request::<App, _, _>(|request, ctx| async move {
        let _closed = Closed::new();
        let suffix = &uuid::Uuid::new_v4().to_string()[..8];
        let email = format!("mcp-{suffix}@example.com");
        let r = request
            .post("/auth/dev-login")
            .json(&sign_in(
                &email,
                &format!("3{suffix}"),
                &format!("mcp-{suffix}"),
                Some("/oauth/authorize?client_id=x"),
            ))
            .await;
        assert!(r.text().contains("VisualCI opens in about 48 hours"), "{}", r.text());
        // With no session, the authorization page asks them to sign in: there's no consent step to approve, so no
        // code and no token
        assert!(r.headers().get("set-cookie").is_none(), "no session");
        let page: serde_json::Value =
            request.get("/api/ui/oauth/authorize?client_id=x&response_type=code").await.json();
        assert_ne!(page["status"], "consent", "{page}");
        assert!(users::Model::find_by_email(&ctx.db, &email).await.is_err());
    })
    .await;
}
