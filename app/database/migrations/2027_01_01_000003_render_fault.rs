//! Whose fault a failed render was (9 Dec 2026): `input` when the renderer found the PDF itself can't be read or drawn,
//! shown to the person on the snapshot and left out of VisualCIRendersFailing; none for the renderer's own failures
//! (a timeout, a crash, running out of memory). `visualci_renders_finished_24h` splits its failures by it.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE renders ADD COLUMN fault text;
";
