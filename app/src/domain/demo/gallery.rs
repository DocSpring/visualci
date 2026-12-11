//! The blog's build publishes its screenshot in the project's gallery with no title in visualci.yml's
//! `gallery.entries`, so its build page warns (`gallery_titles`), and a `Press` group publishes its media kit PDF
//! (`pdfs: true`), which its settings list.

use super::content::{LETTER, Screen, feed, on_paper, receipt, screen};
use super::{At, Item, Seeder};
use crate::models::Project;

impl Seeder<'_> {
    /// The blog's one build: its home page and its feed, with the gallery on and a `gallery` group that publishes
    /// `home`, which no entry titles, and its media kit PDF.
    pub(super) async fn blog_gallery(&self, blog: &Project) -> laravel::Result<()> {
        let id = blog.id;
        laravel::db::query!("UPDATE projects SET gallery_enabled = true WHERE id = {id}").update().await?;
        let blog = Project::find_or_fail(id).await?;
        let config = serde_json::json!({ "gallery": { "groups": [
            { "name": "Blog", "include": ["home"] },
            { "name": "Press", "include": ["media-kit.pdf"], "pdfs": true },
        ] } });
        let at =
            At { commit: "1111111111111111111111111111111111111111", branch: "main", pr_number: None, parents: &[] };
        let items = vec![
            Item::Image { name: "home", png: screen(640, 400, Screen::default()) },
            Item::Text { name: "feed.xml", content_type: "text/plain", text: feed(3) },
            Item::Pdf { name: "media-kit.pdf", pages: on_paper(receipt(false), LETTER) },
        ];
        let build = Box::pin(self.start_with(&blog, &at, items, Some(config))).await?;
        Box::pin(self.finish(build)).await?;
        Ok(())
    }
}
