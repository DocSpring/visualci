//! OAuth on the MCP server: discovery, a client signing someone up and connecting inside one flow, and the MCP server
//! taking the access token.

use loco_rs::testing::prelude::*;
use serial_test::serial;
use visualci_server::{app::App, models::organizations};

const VERIFIER: &str = "a-pkce-verifier-that-is-long-enough-to-be-valid-0123456789";

fn challenge() -> String {
    use base64::Engine;
    use sha2::Digest;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(VERIFIER.as_bytes()))
}

fn form(pairs: &[(&str, &str)]) -> String {
    let mut s = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in pairs {
        s.append_pair(k, v);
    }
    s.finish()
}

/// The `name=value` pairs of a response's `Set-Cookie` headers, for the next request's `Cookie`.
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

#[tokio::test]
#[serial]
async fn discovery_points_mcp_clients_at_the_oauth_server() {
    request::<App, _, _>(|request, _ctx| async move {
        let meta: serde_json::Value = request.get("/.well-known/oauth-authorization-server").await.json();
        assert_eq!(meta["code_challenge_methods_supported"], serde_json::json!(["S256"]));
        assert_eq!(meta["authorization_response_iss_parameter_supported"], true);
        let issuer = meta["issuer"].as_str().unwrap().to_string();
        assert!(meta["authorization_endpoint"].as_str().unwrap().ends_with("/oauth/authorize"));
        let resource: serde_json::Value = request.get("/.well-known/oauth-protected-resource/mcp").await.json();
        assert_eq!(resource["resource"], format!("{issuer}/mcp"));
        assert_eq!(resource["authorization_servers"], serde_json::json!([issuer]));
        // Each endpoint names only its own scope: the public one never advertises the staff-only `admin`.
        assert_eq!(resource["scopes_supported"], serde_json::json!(["mcp"]), "{resource}");
        let admin: serde_json::Value = request.get("/.well-known/oauth-protected-resource/mcp/admin").await.json();
        assert_eq!(admin["scopes_supported"], serde_json::json!(["admin"]), "{admin}");

        let response =
            request.post("/mcp").json(&serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
        assert_eq!(response.status_code(), 401);
        let www = response.headers()["www-authenticate"].to_str().unwrap().to_string();
        assert!(www.contains("/.well-known/oauth-protected-resource/mcp"), "{www}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn someone_new_signs_up_and_connects_a_client_in_one_flow() {
    request::<App, _, _>(|request, ctx| async move {
        let reg: serde_json::Value = request
            .post("/oauth/register")
            .json(&serde_json::json!({"client_name": "Cursor", "redirect_uris": ["cursor://anysphere/cb"],
                "token_endpoint_auth_method": "none"}))
            .await
            .json();
        let client_id = reg["client_id"].as_str().unwrap().to_string();
        let challenge = challenge();
        let query = form(&[
            ("response_type", "code"),
            ("client_id", &client_id),
            ("redirect_uri", "cursor://anysphere/cb"),
            ("state", "st"),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ]);

        // Signed out: the page is the app's, and what it shows is the sign-in step, naming the app.
        let page = request.get(&format!("/oauth/authorize?{query}")).await;
        assert_eq!(page.status_code(), 200);
        assert!(page.text().contains("<div id=\"root\"") || page.text().contains("id=\"root\""), "the app's shell");
        let data: serde_json::Value = request.get(&format!("/api/ui/oauth/authorize?{query}")).await.json();
        assert_eq!(data["status"], "sign_in");
        assert_eq!(data["app"]["name"], "Cursor");
        assert_eq!(data["app"]["verdict"], "unreviewed");
        let return_to = data["return_to"].as_str().unwrap().to_string();
        assert!(return_to.starts_with("/oauth/authorize?"), "{return_to}");

        // Signing up from there: a new account, its own organization and project, and the marker.
        let email = format!("{}@example.com", uuid::Uuid::new_v4());
        let login =
            request.post("/auth/dev-login").json(&serde_json::json!({"email": email, "return_to": return_to})).await;
        assert_eq!(login.status_code(), 200, "{}", login.text());
        let jar = cookies(&login);
        assert!(jar.contains("vci_signed_up_for="), "{jar}");
        let user = visualci_server::models::users::Model::find_by_email(&ctx.db, &email).await.unwrap();
        let orgs = organizations::Model::for_user(&ctx.db, user.id).await.unwrap();
        assert_eq!(orgs.len(), 1, "a personal organization");
        let projects = visualci_server::models::projects::Model::for_organization(&ctx.db, orgs[0].id).await.unwrap();
        assert_eq!(projects.iter().map(|p| p.slug.as_str()).collect::<Vec<_>>(), ["default"]);

        // The consent step. Its page lets browsers send the app's Origin on the form post (checked below).
        let shell = request.get(&format!("/oauth/authorize?{query}")).add_header("cookie", jar.clone()).await;
        assert_eq!(shell.status_code(), 200, "{}", shell.text());
        assert_eq!(shell.headers()["referrer-policy"], "same-origin");
        // The app's policy, with no form-action: a client's callback may redirect again, and Chrome would block that
        // hop.
        let csp = shell.headers()["content-security-policy"].to_str().unwrap().to_string();
        assert!(csp.contains("frame-ancestors 'none'") && csp.contains("script-src 'self'"), "{csp}");
        assert!(!csp.contains("form-action"), "{csp}");
        let data: serde_json::Value =
            request.get(&format!("/api/ui/oauth/authorize?{query}")).add_header("cookie", jar.clone()).await.json();
        assert_eq!(data["status"], "consent", "{data}");
        assert_eq!(data["just_signed_up"], true);
        assert_eq!(data["scopes"], serde_json::json!(["mcp"]));
        let csrf = data["csrf"].as_str().unwrap().to_string();
        let mut fields: Vec<(String, String)> =
            serde_json::from_value(data["hidden"].clone()).expect("hidden fields are pairs");

        // A form without the right CSRF token is refused.
        let bad: Vec<(&str, &str)> = fields
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .chain([("csrf", "nope"), ("decision", "approve")])
            .collect();
        let refused = request.post("/oauth/authorize").add_header("cookie", jar.clone()).form(&bad).await;
        assert_eq!(refused.status_code(), 403);
        assert!(refused.text().contains("different sign-in"), "{}", refused.text());

        fields.push(("csrf".into(), csrf));
        fields.push(("decision".into(), "approve".into()));
        let pairs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        // What browsers send: the app's own Origin goes through to the CSRF check (the consent page's referrer policy
        // is `same-origin`, so they send it); another site's, or `null`, is refused.
        for origin in ["https://evil.example", "null"] {
            let refused = request
                .post("/oauth/authorize")
                .add_header("cookie", jar.clone())
                .add_header("origin", origin)
                .form(&pairs)
                .await;
            assert_eq!(refused.status_code(), 403, "Origin: {origin}");
            assert!(refused.text().contains("another site"), "{}", refused.text());
        }
        let app_origin = visualci_server::settings::Settings::from_context(&ctx).unwrap().app_url().to_string();
        let approved = request
            .post("/oauth/authorize")
            .add_header("cookie", jar.clone())
            .add_header("origin", app_origin.as_str())
            .form(&pairs)
            .await;
        assert_eq!(approved.status_code(), 303, "{}", approved.text());
        let location = approved.headers()["location"].to_str().unwrap().to_string();
        assert!(location.starts_with("cursor://anysphere/cb?code="), "{location}");
        assert!(
            cookies(&approved).is_empty() || !cookies(&approved).contains("vci_signed_up_for=c"),
            "the marker is cleared"
        );
        let back: std::collections::HashMap<String, String> =
            url::Url::parse(&location).unwrap().query_pairs().into_owned().collect();
        assert_eq!(back["state"], "st");

        let token: serde_json::Value = request
            .post("/oauth/token")
            .form(&[
                ("grant_type", "authorization_code"),
                ("client_id", client_id.as_str()),
                ("code", back["code"].as_str()),
                ("code_verifier", VERIFIER),
            ])
            .await
            .json();
        let access = token["access_token"].as_str().unwrap_or_else(|| panic!("an access token: {token}")).to_string();
        assert!(access.starts_with("vca_"), "{access}");

        // The MCP server takes it, acting as the new user.
        let response = request
            .post("/mcp")
            .add_header("authorization", format!("Bearer {access}"))
            .add_header("accept", "application/json, text/event-stream")
            .json(&serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "whoami", "arguments": {}}}))
            .await;
        assert_eq!(response.status_code(), 200, "{}", response.text());
        let body: serde_json::Value = response.json();
        let me = &body["result"]["structuredContent"];
        assert_eq!(me["kind"], "user", "{body}");
        assert_eq!(me["organizations"][0]["slug"], orgs[0].slug.as_str());

        // A review over MCP records the app it came through and the agent that sent it.
        let project = format!("{}/default", orgs[0].slug);
        let tool = |name: &'static str, args: serde_json::Value| {
            let request = &request;
            let access = access.clone();
            async move {
                let response = request
                    .post("/mcp")
                    .add_header("authorization", format!("Bearer {access}"))
                    .add_header("accept", "application/json, text/event-stream")
                    .add_header("x-agent", "visualci dogfood")
                    .json(&serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                        "params": {"name": name, "arguments": args}}))
                    .await;
                let body: serde_json::Value = response.json();
                assert!(body["result"]["isError"] != true, "{name}: {body}");
                body["result"]["structuredContent"].clone()
            }
        };
        tool("create_build", serde_json::json!({"project": project, "commit": "abc", "branch": "main"})).await;
        let text = "hello\n";
        {
            use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
            let sha = visualci_core::sha256_hex(text.as_bytes());
            let blob = visualci_server::models::blobs::Model::register(&ctx.db, &sha, 6, "text/plain").await.unwrap();
            let mut active = blob.into_active_model();
            active.uploaded_at = Set(Some(chrono::Utc::now().into()));
            active.update(&ctx.db).await.unwrap();
        }
        use base64::Engine;
        let content = base64::engine::general_purpose::STANDARD.encode(text);
        tool(
            "upload_snapshots",
            serde_json::json!({"project": project, "build": "1",
            "files": [{"name": "greeting", "content_base64": content, "filename": "greeting.txt"}]}),
        )
        .await;
        tool("finalize_build", serde_json::json!({"project": project, "build": "1"})).await;
        tool("review", serde_json::json!({"project": project, "build": "1", "action": "approve"})).await;
        let build: serde_json::Value = request
            .get(&format!("/api/ui/orgs/{}/projects/default/builds/1", orgs[0].slug))
            .add_header("cookie", jar.clone())
            .await
            .json();
        let review = &build["reviews"][0];
        assert_eq!(review["action"], "approve", "{build}");
        assert_eq!(review["client"], "Cursor");
        assert_eq!(review["agent"], "visualci dogfood");
        assert_eq!(review["user"]["name"], user.name.as_str());

        // The account lists the app, and disconnecting it stops the token at once.
        let list: serde_json::Value =
            request.get("/api/ui/me/connections").add_header("cookie", jar.clone()).await.json();
        assert_eq!(list["connections"][0]["name"], "Cursor", "{list}");
        let gone = request
            .delete(&format!("/api/ui/me/connections?client_id={client_id}"))
            .add_header("cookie", jar.clone())
            .await;
        assert_eq!(gone.status_code(), 200, "{}", gone.text());
        let after = request
            .post("/mcp")
            .add_header("authorization", format!("Bearer {access}"))
            .add_header("accept", "application/json, text/event-stream")
            .json(&serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))
            .await;
        assert_eq!(after.status_code(), 401);
    })
    .await;
}
