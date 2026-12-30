//! Onboarding steps that only the web app sees ([`crate::onboarding::Step`]): the create-project form opening and the
//! setup prompt copied, which the app posts, and the setup checklist's run-locally link, which goes through here on
//! its way to the docs.

use laravel::auth::{Auth, Authenticated};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::config::HostUrls;
use crate::models::User;
use crate::onboarding::{Step, note};

pub fn routes(route: &mut Router) {
    route.get("/cli/local", local_docs);
    route.post("/api/ui/me/create-form-opened", create_form_opened);
    route.post("/api/ui/me/prompt-copied", prompt_copied);
}

/// `GET /cli/local`: on to the run-locally docs, noting the step for someone signed in. Never in the way.
pub async fn local_docs(auth: Auth<User>, hosts: laravel::config::Section<HostUrls>) -> Redirect {
    if let Ok(Some(user)) = auth.user().await {
        note(user.id, Step::DocsOpened).await;
    }
    Redirect::to(format!("{}/docs/local/", hosts.site()))
}

/// `POST /api/ui/me/create-form-opened`: the create-project form opened.
pub async fn create_form_opened(Authenticated(user): Authenticated<User>) -> Json<Value> {
    note(user.id, Step::CreateFormOpened).await;
    Json(json!({}))
}

/// `POST /api/ui/me/prompt-copied`: the setup prompt for a coding agent was copied.
pub async fn prompt_copied(Authenticated(user): Authenticated<User>) -> Json<Value> {
    note(user.id, Step::PromptCopied).await;
    Json(json!({}))
}
