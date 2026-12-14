//! A project's gallery manifest (`/g/<org>/<project>/gallery.json`): its groups, their screenshots and PDFs, and, for
//! a project whose builds are public, the builds it's drawn from. See `http::gallery` for how it's served.

use std::collections::HashMap;

use super::gallery::{Published, Thumb, item_url, snapshot_url, versioned};
use crate::models::Build;

/// A build a gallery is drawn from: its suite's newest on the default branch. A page built from the manifest compares
/// `commit` with its own to tell whether the gallery has caught up (12 Dec 2026: visualci.com's /screenshots/ was
/// redrawn from the build before its own, with nothing to say so).
#[derive(Debug, Clone)]
pub struct Source {
    pub suite: String,
    pub number: i32,
    pub commit: String,
    pub review: String,
}

impl Source {
    #[must_use]
    pub fn of(build: &Build) -> Self {
        Self {
            suite: build.name.clone(),
            number: build.number,
            commit: build.commit_sha.clone(),
            review: build.review_state.clone(),
        }
    }

    fn manifest(&self, app_url: &str, org: &str, project: &str) -> serde_json::Value {
        serde_json::json!({
            "suite": self.suite, "number": self.number, "commit": self.commit, "review": self.review,
            "url": format!("{}/{org}/{project}/builds/{}", app_url.trim_end_matches('/'), self.number),
        })
    }
}

impl Published {
    /// The manifest: groups in order with their items, and nothing that changes unless the images do, but for `builds` (below) and each
    /// item's average colour and ThumbHash (`color`, `thumbhash`), which appear once when the previews job fills in an
    /// older image's (a version's manifest too: it's cached for a day, never immutably). Each item also has its
    /// file's size (`bytes`), and its thumbnail (`thumb`) when it has one. With `snapshot_links` (only for a
    /// project whose builds are public, the check the build pages make), each item also links to the snapshot that
    /// published it (`snapshot`), and the manifest lists the builds it's drawn from (`builds`: each suite's newest on
    /// the default branch, with its commit and review), so a page built from it can tell whether it's caught up with a
    /// commit; otherwise nothing about builds is in it at all, since even a build number tells outsiders about a private
    /// project's activity.
    #[must_use]
    pub fn manifest(
        &self,
        app_url: &str,
        org: &str,
        project: &str,
        thumbs: &HashMap<String, Option<Thumb>>,
        snapshot_links: bool,
    ) -> serde_json::Value {
        let groups: Vec<serde_json::Value> = self
            .groups
            .iter()
            .map(|(name, title)| {
                let items: Vec<serde_json::Value> = self
                    .items
                    .iter()
                    .filter(|i| &i.group == name)
                    .map(|i| {
                        let mut item = serde_json::json!({
                            "name": i.name, "platform": i.platform,
                            "url": versioned(&item_url(app_url, org, project, &i.path), &i.sha256),
                            "width": i.width, "height": i.height, "bytes": i.bytes, "sha256": i.sha256,
                            "since": i.since,
                        });
                        for (key, value) in [
                            ("color", &i.color),
                            ("thumbhash", &i.thumbhash),
                            ("title", &i.title),
                            ("description", &i.description),
                        ] {
                            value.iter().for_each(|v| item[key] = serde_json::json!(v));
                        }
                        if let Some((number, pid)) = i.snapshot.filter(|_| snapshot_links) {
                            item["snapshot"] = serde_json::json!(snapshot_url(app_url, org, project, number, pid));
                        }
                        if let Some(t) = thumbs.get(&i.sha256).and_then(Option::as_ref).filter(|_| i.wants_thumb()) {
                            item["thumb"] = serde_json::json!({
                                "url": versioned(&item_url(app_url, org, project, &i.thumb_path()), &t.sha256),
                                "width": t.width, "height": t.height, "bytes": t.bytes,
                            });
                        }
                        item
                    })
                    .collect();
                let mut group = serde_json::json!({ "name": name, "title": title, "items": items });
                // Only in a group that has some, so a gallery of images has the manifest it always had.
                let documents: Vec<serde_json::Value> = self
                    .documents
                    .iter()
                    .filter(|d| &d.group == name)
                    .map(|d| d.manifest(app_url, org, project, snapshot_links))
                    .collect();
                if !documents.is_empty() {
                    group["documents"] = serde_json::json!(documents);
                }
                group
            })
            .collect();
        let mut body = serde_json::json!({ "project": format!("{org}/{project}"), "groups": groups });
        if snapshot_links {
            let builds: Vec<serde_json::Value> =
                self.builds.iter().map(|b| b.manifest(app_url, org, project)).collect();
            body["builds"] = serde_json::json!(builds);
        }
        body
    }
}
