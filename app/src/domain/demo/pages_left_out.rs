//! `pages` in the screenshots (sc-12360): Mae, admin of Almanac, an organization of her own so no other shot
//! changes. Its `reports` project's main build has two five-page PDFs. Pull request #1 (`summary-pages`) adds
//! `pages: "1,last"` to visualci.yml and redraws page 3 of both. The statement's first page changed too, so it's a
//! change with page 3 not compared (`app/snapshot/not-compared`). The annual report differs only on page 3, so it's
//! unchanged, listed with the snapshots the new visualci.yml hides (`app/build/not-compared`).

use laravel::db;
use laravel::model::create;

use super::content::{PAGE_H, PAGE_W, PdfPage};
use super::{At, Item, Seeder, seed_org, seed_project};
use crate::models::User;

/// A five-page document: `title` on page 1, its accent colour on every page. `revised` redraws page 3's figures, and
/// `new_total` the first page's total.
fn document(title: &'static str, accent: [u8; 3], revised: bool, new_total: bool) -> Vec<PdfPage> {
    let page = |lines: Vec<&'static str>| PdfPage { lines, accent, size: [PAGE_W, PAGE_H], glyph: 6, render: None };
    vec![
        page(vec![
            title,
            "Almanac Ltd",
            "Year ended 31 December 2026",
            if new_total { "Total, restated  $1,284,300" } else { "Total  $1,280,000" },
        ]),
        page(vec!["Contents", "1  Summary", "2  Contents", "3  Figures", "4  Notes", "5  Approval"]),
        page(if revised {
            vec!["Figures", "Q1  $310,200", "Q2  $322,900", "Q3  $318,400", "Q4  $332,800", "Restated: Q2"]
        } else {
            vec!["Figures", "Q1  $310,200", "Q2  $318,600", "Q3  $318,400", "Q4  $332,800"]
        }),
        page(vec!["Notes", "Figures are unaudited", "Amounts in US dollars"]),
        page(vec!["Approval", "Approved by the board", "Signed: M. Jemison"]),
    ]
}

impl Seeder<'_> {
    pub(super) async fn pages_left_out(&self) -> laravel::Result<()> {
        let mae =
            create!(User { pid: laravel::str::uuid7(), name: "Mae Jemison", email: "mae@example.com", staff: false })
                .await?;
        let id = mae.id;
        db::query!("UPDATE users SET signup_notified_at = now() WHERE id = {id}").update().await?;
        let almanac = seed_org("almanac", "Almanac", id).await?;
        let reports = seed_project(&almanac, "reports", "Reports").await?;
        let (green, violet) = ([22, 163, 74], [124, 58, 237]);
        let items = |pr: bool| {
            vec![
                Item::Pdf { name: "statement.pdf", pages: document("Statement", green, pr, pr) },
                Item::Pdf { name: "annual-report.pdf", pages: document("Annual report", violet, pr, false) },
            ]
        };
        let main = "2c3d4e5f60718293a4b5c6d7e8f9012345678ab1";
        Box::pin(self.build(&reports, main, "main", None, &[], items(false))).await?;
        let at = At {
            commit: "3d4e5f60718293a4b5c6d7e8f9012345678ab1c2",
            branch: "summary-pages",
            pr_number: Some(1),
            parents: &[main],
        };
        let config = serde_json::json!({ "pages": "1,last" });
        let build = Box::pin(self.start_with(&reports, &at, items(true), Some(config))).await?;
        Box::pin(self.finish(build)).await?;
        Ok(())
    }
}
