use loco_rs::cli;
use migration::Migrator;
use visualci_server::app::App;

#[tokio::main]
async fn main() -> loco_rs::Result<()> {
    cli::main::<App, Migrator>().await
}
