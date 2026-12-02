//! `cargo loco task screenshots:seed`: fill an empty database with the fixed dataset VisualCI's own screenshots are
//! taken against (`scripts/screenshots/`). Two organizations (one on each plan), projects with builds that cover every
//! kind of change (image, PDF, JSON, HTML and text; added, removed and failed snapshots), reviews and credit usage.
//!
//! The builds go through the real pipeline (`register_snapshots`, `finalize_shard`, `process`), so what the pages
//! show is what the app produces. PDFs are the exception: their renders are recorded as done, with page images drawn
//! here, since rendering needs the render node. Afterwards every id the pages show (UUIDs, token prefixes) and every
//! timestamp is set to a fixed value, so the same code gives the same pixels on every run. The screenshot browser
//! freezes its clock at `NOW` and the server reads `VISUALCI_NOW` for the month's credit usage.

use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};
use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

use crate::{
    blobstore::BlobStore,
    models::{
        _entities::users,
        blobs, builds,
        builds::CreateParams,
        organizations, project_tokens, projects,
        renders::{self, RenderPage},
        snapshots::SnapshotParams,
        user_tokens,
    },
    settings::Settings,
};

/// The moment the screenshots show: the browser's frozen clock and `VISUALCI_NOW`.
pub const NOW: &str = "2026-11-20T15:00:00Z";
/// The signed-in user in the screenshots.
pub const EMAIL: &str = "ada@example.com";

pub struct ScreenshotsSeed;

#[async_trait]
impl Task for ScreenshotsSeed {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "screenshots:seed".to_string(),
            detail: "Fill an empty database with the fixed dataset for VisualCI's own screenshots.\nUsage:\ncargo loco task screenshots:seed".to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, _vars: &task::Vars) -> Result<()> {
        let db = &ctx.db;
        let existing = organizations::Entity::find().count(db).await?;
        if existing > 0 {
            return Err(Error::string("screenshots:seed needs an empty database (run `db reset` first)"));
        }
        let settings = Settings::from_context(ctx)?;
        let store = BlobStore::from_context(ctx)?;
        let seed = Seeder { db, store: &store, renderer_version: &settings.renderer_version };
        seed.run().await?;
        println!("seeded; sign in as {EMAIL}");
        Ok(())
    }
}

/// The demo's builds (visualci/demo, `demo:reset`): the same web-app builds the screenshots show, through the real
/// pipeline, with `reviewer` approving one of them.
///
/// # Errors
/// On a database or storage error.
pub async fn demo_builds(
    db: &DatabaseConnection,
    store: &BlobStore,
    renderer_version: &str,
    project: &projects::Model,
    reviewer: i64,
) -> Result<()> {
    Seeder { db, store, renderer_version }.web_builds(project, reviewer).await
}

struct Seeder<'a> {
    db: &'a DatabaseConnection,
    store: &'a BlobStore,
    renderer_version: &'a str,
}

/// One snapshot to send in a build.
enum Item {
    Image {
        name: &'static str,
        png: Vec<u8>,
    },
    Text {
        name: &'static str,
        content_type: &'static str,
        text: String,
    },
    Pdf {
        name: &'static str,
        pages: Vec<PdfPage>,
    },
    /// A PDF that was never uploaded: the snapshot fails.
    MissingPdf {
        name: &'static str,
    },
}

#[derive(Clone)]
struct PdfPage {
    /// Lines of text, drawn as bars and recorded as the page's text.
    lines: Vec<&'static str>,
    accent: [u8; 3],
}

impl Seeder<'_> {
    async fn run(&self) -> Result<()> {
        let ada = self.user("Ada Lovelace", EMAIL, "ada").await?;
        let grace = self.user("Grace Hopper", "grace@example.com", "grace").await?;

        // Acme: the Team plan, two projects, a teammate.
        let acme = organizations::Model::create_with_admin(self.db, "acme", "Acme", ada.id).await?;
        self.sql(&format!(
            "INSERT INTO memberships (organization_id, user_id, role, source, synced_at) VALUES ({}, {}, 'member', 'github', now())",
            acme.id, grace.id
        ))
        .await?;
        self.sql(&format!(
            "UPDATE organizations SET plan = 'team', stripe_customer_id = 'cus_seed', \
             stripe_subscription_id = 'sub_seed', credits_balance = 50000 WHERE id = {}",
            acme.id
        ))
        .await?;
        let web = projects::Model::create(self.db, acme.id, "web", "Web app").await?;
        self.sql(&format!("UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', forge_installation = '1' WHERE id = {}", web.id)).await?;
        let invoices = projects::Model::create(self.db, acme.id, "invoices", "Invoices").await?;
        project_tokens::Model::generate(self.db, web.id, "GitHub Actions").await?;
        project_tokens::Model::generate(self.db, invoices.id, "CircleCI").await?;
        user_tokens::Model::generate(self.db, ada.id, "Claude Code").await?;

        // Side project: the Free plan, one project.
        let side = organizations::Model::create_with_admin(self.db, "side-project", "Side project", ada.id).await?;
        let blog = projects::Model::create(self.db, side.id, "blog", "Blog").await?;

        self.web_builds(&web, ada.id).await?;
        self.invoice_builds(&invoices).await?;
        self.build(
            &blog,
            "1111111111111111111111111111111111111111",
            "main",
            None,
            &[],
            vec![
                Item::Image { name: "home", png: screen(640, 400, Screen::default()) },
                Item::Text { name: "feed.xml", content_type: "text/plain", text: feed(3) },
            ],
        )
        .await?;

        self.fix_ids_and_times().await
    }

    /// The web app: a baseline, an unchanged build, a PR with every kind of change, and a reviewed branch.
    async fn web_builds(&self, web: &projects::Model, reviewer: i64) -> Result<()> {
        let base = || {
            vec![
                Item::Image { name: "dashboard/1440-light", png: screen(720, 450, Screen::default()) },
                Item::Image { name: "dashboard/390-light", png: screen(195, 420, Screen::default()) },
                Item::Image {
                    name: "settings/1440-light",
                    png: screen(720, 450, Screen { cards: 2, ..Screen::default() }),
                },
                Item::Image {
                    name: "signup/1440-light",
                    png: screen(720, 450, Screen { cards: 1, ..Screen::default() }),
                },
                Item::Pdf { name: "receipt.pdf", pages: receipt(false) },
                Item::Text { name: "api/orders.json", content_type: "application/json", text: orders_json(false) },
                Item::Text { name: "emails/welcome.html", content_type: "text/html", text: welcome_html(false) },
                Item::Text { name: "cli/help.txt", content_type: "text/plain", text: help_text(false) },
            ]
        };
        let c1 = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
        let c2 = "b2c3d4e5f60718293a4b5c6d7e8f901234567890";
        self.build(web, c1, "main", None, &[], base()).await?;
        self.build(web, c2, "main", None, &[c1], base()).await?;

        // PR #42: every kind of change.
        let changed = vec![
            Item::Image {
                name: "dashboard/1440-light",
                png: screen(720, 450, Screen { button: [22, 163, 74], ..Screen::default() }),
            },
            // The phone page grew taller: a resized pair.
            Item::Image {
                name: "dashboard/390-light",
                png: screen(195, 520, Screen { footer: true, ..Screen::default() }),
            },
            Item::Image {
                name: "settings/1440-light",
                png: screen(720, 450, Screen { cards: 2, ..Screen::default() }),
            },
            Item::Image {
                name: "checkout/1440-light",
                png: screen(720, 450, Screen { cards: 4, ..Screen::default() }),
            },
            Item::Pdf { name: "receipt.pdf", pages: receipt(true) },
            Item::Text { name: "api/orders.json", content_type: "application/json", text: orders_json(true) },
            Item::Text { name: "emails/welcome.html", content_type: "text/html", text: welcome_html(true) },
            Item::Text { name: "cli/help.txt", content_type: "text/plain", text: help_text(true) },
        ];
        let c3 = "c3d4e5f60718293a4b5c6d7e8f9012345678901a";
        let _pr = self.build(web, c3, "checkout-redesign", Some(42), &[c2], changed).await?;

        // A branch whose changes are approved.
        let mut footer = base();
        footer[2] = Item::Image {
            name: "settings/1440-light",
            png: screen(720, 450, Screen { cards: 2, footer: true, ..Screen::default() }),
        };
        let c4 = "d4e5f60718293a4b5c6d7e8f9012345678901a2b";
        let reviewed = self.build(web, c4, "fix-footer", Some(41), &[c2], footer).await?;
        reviewed.review(self.db, Some(reviewer), &builds::Via::default(), "approve", None, None).await?;
        Ok(())
    }

    /// Invoices: a baseline and a build whose PDF never arrived.
    async fn invoice_builds(&self, invoices: &projects::Model) -> Result<()> {
        let c1 = "e5f60718293a4b5c6d7e8f9012345678901a2b3c";
        self.build(
            invoices,
            c1,
            "main",
            None,
            &[],
            vec![Item::Pdf { name: "invoice_typical.pdf", pages: receipt(false) }],
        )
        .await?;
        let c2 = "f60718293a4b5c6d7e8f9012345678901a2b3c4d";
        self.build(
            invoices,
            c2,
            "main",
            None,
            &[c1],
            vec![
                Item::Pdf { name: "invoice_typical.pdf", pages: receipt(false) },
                Item::MissingPdf { name: "invoice_long.pdf" },
            ],
        )
        .await?;
        Ok(())
    }

    async fn user(&self, name: &str, email: &str, login: &str) -> Result<users::Model> {
        let user = users::ActiveModel {
            pid: Set(Uuid::new_v4()),
            email: Set(email.to_string()),
            password: Set(String::new()),
            api_key: Set(format!("lo-{}", Uuid::new_v4())),
            name: Set(name.to_string()),
            ..Default::default()
        }
        .insert(self.db)
        .await?;
        crate::models::_entities::identities::ActiveModel {
            user_id: Set(user.id),
            forge: Set("github".to_string()),
            forge_user_id: Set(format!("{}", 1000 + user.id)),
            login: Set(login.to_string()),
            ..Default::default()
        }
        .insert(self.db)
        .await?;
        Ok(user)
    }

    /// Send a build through the pipeline and return it, completed.
    async fn build(
        &self,
        project: &projects::Model,
        commit: &str,
        branch: &str,
        pr_number: Option<i32>,
        parents: &[&str],
        items: Vec<Item>,
    ) -> Result<builds::Model> {
        let params = CreateParams {
            commit: commit.to_string(),
            branch: branch.to_string(),
            pr_number,
            parent_commits: parents.iter().map(ToString::to_string).collect(),
            mode: "ci".to_string(),
            name: "default".to_string(),
            shard_total: 1,
            subset: false,
            nonce: None,
            config: None,
            environment: Some("ci".to_string()),
            environment_info: None,
        };
        let build = builds::Model::create(self.db, project, &params).await?;
        let mut snapshots = Vec::new();
        for item in items {
            snapshots.push(self.snapshot(project, item).await?);
        }
        build.register_snapshots(self.db, project, self.renderer_version, &snapshots).await?;
        let build = build.finalize_shard(self.db, None, false).await?;
        let id = build.id;
        if !build.process(self.db, self.store, self.renderer_version).await? {
            return Err(Error::string(&format!("build {id} didn't conclude")));
        }
        Ok(builds::Model::find_by_id(self.db, id).await?)
    }

    /// Store an item's bytes and describe it the way the CLI would.
    async fn snapshot(&self, project: &projects::Model, item: Item) -> Result<SnapshotParams> {
        let params = |name: &str, kind: &str, fingerprint: String, sha256: String, size: i64, content_type: &str| {
            SnapshotParams {
                name: name.to_string(),
                platform: if kind == "image" { "chrome-linux".to_string() } else { String::new() },
                kind: kind.to_string(),
                fingerprint,
                sha256,
                size,
                content_type: content_type.to_string(),
                threshold: None,
                ignore_anti_aliasing: None,
                engine: None,
                format: None,
                meta: serde_json::json!({}),
                ignore: None,
            }
        };
        Ok(match item {
            Item::Image { name, png } => {
                let fingerprint =
                    visualci_core::image_hash::fingerprint_bytes(&png).map_err(|e| Error::string(&e.to_string()))?;
                let size = png.len() as i64;
                let blob = blobs::Model::store(self.db, self.store, png, "image/png").await?;
                params(name, "image", fingerprint, blob.sha256, size, "image/png")
            }
            Item::Text { name, content_type, text } => {
                let fingerprint = visualci_core::sha256_hex(text.as_bytes());
                let size = text.len() as i64;
                let blob = blobs::Model::store(self.db, self.store, text.into_bytes(), content_type).await?;
                params(name, "text", fingerprint, blob.sha256, size, content_type)
            }
            Item::Pdf { name, pages } => {
                // The "PDF" is the pages' description; its render is recorded as done with the drawn pages.
                let mut rendered = Vec::new();
                for page in &pages {
                    let png = page_png(page);
                    let image_fingerprint = visualci_core::image_hash::fingerprint_bytes(&png)
                        .map_err(|e| Error::string(&e.to_string()))?;
                    let text = page.lines.join("\n");
                    let blob = blobs::Model::store(self.db, self.store, png, "image/png").await?;
                    rendered.push(RenderPage {
                        image: blob.sha256,
                        image_fingerprint,
                        fingerprint: visualci_core::sha256_hex(text.as_bytes()),
                        width: PAGE_W,
                        height: PAGE_H,
                        text,
                    });
                }
                let source: String = rendered.iter().map(|p| p.fingerprint.as_str()).collect();
                let fingerprint = visualci_core::sha256_hex(source.as_bytes());
                let blob = blobs::Model::store(self.db, self.store, source.into_bytes(), "application/pdf").await?;
                let renderer_key = projects::renderer_key(&project.renderer, project.dpi, self.renderer_version);
                let render =
                    renders::Model::find_or_queue(self.db, project.id, &fingerprint, &renderer_key, &blob.sha256)
                        .await?;
                if render.state != "done" {
                    render.into_active_model().complete(self.db, &rendered).await?;
                }
                params(name, "document", fingerprint, blob.sha256, blob.size, "application/pdf")
            }
            Item::MissingPdf { name } => {
                let sha = visualci_core::sha256_hex(name.as_bytes());
                params(name, "document", sha.clone(), sha, 2048, "application/pdf")
            }
        })
    }

    async fn sql(&self, sql: &str) -> Result<()> {
        self.db.execute_raw(Statement::from_string(DbBackend::Postgres, sql.to_string())).await?;
        Ok(())
    }

    /// Every UUID, token prefix and timestamp the pages show, set from the row's id (ids are fixed in a fresh
    /// database) so every run gives the same values.
    async fn fix_ids_and_times(&self) -> Result<()> {
        let t0 = "timestamptz '2026-11-20 09:00:00+00'";
        for table in ["users", "organizations", "projects", "builds", "snapshots"] {
            self.sql(&format!("UPDATE {table} SET pid = md5('{table}:' || id)::uuid")).await?;
        }
        for table in ["users", "organizations", "projects", "memberships", "blobs", "renders", "diffs"] {
            self.sql(&format!(
                "UPDATE {table} SET created_at = {t0} - interval '30 days', updated_at = {t0} - interval '30 days'"
            ))
            .await?;
        }
        self.sql("UPDATE blobs SET uploaded_at = created_at").await?;
        // Builds an hour apart, each taking three minutes.
        self.sql(&format!(
            "UPDATE builds SET created_at = {t0} + (id - 1) * interval '1 hour', \
             finalized_at = {t0} + (id - 1) * interval '1 hour' + interval '2 minutes', \
             completed_at = {t0} + (id - 1) * interval '1 hour' + interval '3 minutes', \
             updated_at = {t0} + (id - 1) * interval '1 hour' + interval '3 minutes'"
        ))
        .await?;
        self.sql(
            "UPDATE snapshots s SET created_at = b.created_at, updated_at = b.completed_at FROM builds b \
             WHERE b.id = s.build_id",
        )
        .await?;
        self.sql("UPDATE snapshot_pages p SET created_at = s.created_at, updated_at = s.updated_at FROM snapshots s WHERE s.id = p.snapshot_id").await?;
        self.sql(
            "UPDATE reviews r SET created_at = b.completed_at + interval '20 minutes', \
             updated_at = b.completed_at + interval '20 minutes' FROM builds b WHERE b.id = r.build_id",
        )
        .await?;
        // A build's charge is recorded when it completes; other entries (grants, purchases) a few days earlier.
        self.sql(&format!(
            "UPDATE credit_transactions SET created_at = {t0} - interval '5 days' + id * interval '1 minute', \
             updated_at = {t0} - interval '5 days' + id * interval '1 minute'"
        ))
        .await?;
        self.sql(
            "UPDATE credit_transactions c SET created_at = b.completed_at, updated_at = b.completed_at \
             FROM builds b JOIN projects p ON p.id = b.project_id \
             WHERE c.kind = 'build' AND c.organization_id = p.organization_id \
             AND c.reference LIKE 'build ' || p.slug || '/' || b.number || ':%'",
        )
        .await?;
        for table in ["project_tokens", "user_tokens"] {
            let prefix = if table == "project_tokens" { "vci_" } else { "vcu_" };
            self.sql(&format!(
                "UPDATE {table} SET token_prefix = '{prefix}' || substr(md5('{table}:' || id), 1, 6), \
                 created_at = {t0} - interval '20 days', updated_at = {t0} - interval '20 days', \
                 last_used_at = {t0} + interval '4 hours'"
            ))
            .await?;
        }
        Ok(())
    }
}

// Drawing. Simple flat shapes, so the images are small and the same on every machine.

const PAGE_W: u32 = 420;
const PAGE_H: u32 = 594;

fn png(image: &RgbaImage) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png).expect("encoding a PNG in memory");
    out.into_inner()
}

fn rect(image: &mut RgbaImage, x: u32, y: u32, w: u32, h: u32, rgb: [u8; 3]) {
    let (iw, ih) = image.dimensions();
    for py in y.min(ih)..(y + h).min(ih) {
        for px in x.min(iw)..(x + w).min(iw) {
            image.put_pixel(px, py, Rgba([rgb[0], rgb[1], rgb[2], 255]));
        }
    }
}

#[derive(Clone, Copy)]
struct Screen {
    cards: u32,
    button: [u8; 3],
    footer: bool,
}

impl Default for Screen {
    fn default() -> Self {
        Self { cards: 3, button: [37, 99, 235], footer: false }
    }
}

/// A made-up app screen: a top bar, a heading, a button and a row of cards.
fn screen(w: u32, h: u32, s: Screen) -> Vec<u8> {
    let mut image = RgbaImage::from_pixel(w, h, Rgba([248, 250, 252, 255]));
    rect(&mut image, 0, 0, w, 36, [15, 23, 42]);
    rect(&mut image, 16, 12, 60, 12, [226, 232, 240]);
    rect(&mut image, 24, 60, w / 3, 18, [30, 41, 59]);
    rect(&mut image, 24, 88, w / 2, 8, [148, 163, 184]);
    rect(&mut image, 24, 110, 96.min(w - 48), 28, s.button);
    let gap = 16;
    let card_w = (w - 48 - gap * (s.cards - 1)) / s.cards;
    for i in 0..s.cards {
        let x = 24 + i * (card_w + gap);
        rect(&mut image, x, 160, card_w, 140.min(h.saturating_sub(200)), [255, 255, 255]);
        rect(&mut image, x + 12, 176, card_w.saturating_sub(24), 10, [100, 116, 139]);
        rect(&mut image, x + 12, 196, card_w / 2, 8, [203, 213, 225]);
    }
    if s.footer {
        rect(&mut image, 0, h - 40, w, 40, [226, 232, 240]);
        rect(&mut image, 24, h - 26, 120, 10, [100, 116, 139]);
    }
    png(&image)
}

/// A PDF page: a coloured header band and a grey bar per line of text, as wide as the line.
fn page_png(page: &PdfPage) -> Vec<u8> {
    let mut image = RgbaImage::from_pixel(PAGE_W, PAGE_H, Rgba([255, 255, 255, 255]));
    rect(&mut image, 32, 32, PAGE_W - 64, 40, page.accent);
    for (i, line) in page.lines.iter().enumerate() {
        let width = (line.len() as u32 * 6).min(PAGE_W - 64);
        rect(&mut image, 32, 96 + i as u32 * 22, width, 9, [71, 85, 105]);
    }
    png(&image)
}

fn receipt(changed: bool) -> Vec<PdfPage> {
    let blue = [37, 99, 235];
    let mut pages = vec![
        PdfPage {
            lines: vec!["Receipt #10422", "Acme Inc.", "20 November 2026", "Billed to: Example Customer"],
            accent: blue,
        },
        PdfPage {
            lines: if changed {
                vec!["Widget x 2   $40.00", "Gadget x 1   $25.00", "Subtotal     $65.00", "Total        $71.50"]
            } else {
                vec!["Widget x 2   $40.00", "Gadget x 1   $25.00", "Total        $65.00"]
            },
            accent: blue,
        },
    ];
    if changed {
        pages.push(PdfPage {
            lines: vec!["Tax summary", "GST 10%      $6.50", "Registered for GST"],
            accent: [22, 163, 74],
        });
    }
    pages
}

fn orders_json(changed: bool) -> String {
    let currency = if changed { r#", "currency": "USD""# } else { "" };
    format!(
        "{{\n  \"orders\": [\n    {{ \"id\": \"ord_1001\", \"status\": \"paid\", \"total\": 6500{currency} }},\n    \
         {{ \"id\": \"ord_1002\", \"status\": \"{}\", \"total\": 1200{currency} }}\n  ],\n  \"has_more\": false\n}}\n",
        if changed { "refunded" } else { "pending" }
    )
}

fn welcome_html(changed: bool) -> String {
    format!(
        "<html>\n<body>\n  <h1>Welcome to Acme</h1>\n  <p>Thanks for signing up.</p>\n  \
         <a href=\"https://example.com/start\" class=\"button\">{}</a>\n</body>\n</html>\n",
        if changed { "Start your trial" } else { "Get started" }
    )
}

fn help_text(changed: bool) -> String {
    let mut text = String::from(
        "Usage: acme <command>\n\nCommands:\n  login     Sign in\n  deploy    Deploy the current directory\n",
    );
    if changed {
        text.push_str("  rollback  Go back to the previous deploy\n");
    }
    text.push_str("  logs      Show recent logs\n");
    text
}

fn feed(items: usize) -> String {
    let mut text = String::from("<rss version=\"2.0\">\n<channel>\n");
    for i in 1..=items {
        text.push_str(&format!("  <item><title>Post {i}</title></item>\n"));
    }
    text.push_str("</channel>\n</rss>\n");
    text
}
