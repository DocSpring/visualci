//! The screenshots' invoices project: a main build of two PDFs, then one where the invoice moved from Letter to A4, a
//! PDF was never uploaded and the credit note has no pages.

use super::content::{A4, LETTER, on_paper, receipt};
use super::{Item, Seeder};
use crate::models::Project;

impl Seeder<'_> {
    pub(super) async fn invoice_builds(&self, invoices: &Project) -> laravel::Result<()> {
        let c1 = "e5f60718293a4b5c6d7e8f9012345678901a2b3c";
        Box::pin(self.build(
            invoices,
            c1,
            "main",
            None,
            &[],
            vec![
                Item::Pdf { name: "invoice_typical.pdf", pages: on_paper(receipt(false), LETTER) },
                Item::Pdf { name: "credit_note.pdf", pages: on_paper(receipt(false), LETTER) },
            ],
        ))
        .await?;
        Box::pin(self.build(
            invoices,
            "f60718293a4b5c6d7e8f9012345678901a2b3c4d",
            "main",
            None,
            &[c1],
            vec![
                // The invoice moved from Letter to A4: a page whose size changed, which has no boxes.
                Item::Pdf { name: "invoice_typical.pdf", pages: on_paper(receipt(false), A4) },
                Item::MissingPdf { name: "invoice_long.pdf" },
                // A PDF with no pages: a result, compared as having none (a change from its base's page).
                Item::Pdf { name: "credit_note.pdf", pages: vec![] },
            ],
        ))
        .await?;
        Ok(())
    }
}
