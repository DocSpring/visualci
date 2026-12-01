//! `cargo loco task stripe:setup`: create or update VisualCI's Stripe products, prices (Team monthly, the credit pack)
//! and customer portal configuration. The server does the same the first time it needs them, so this is for checking
//! a new Stripe account, or applying a price change before anyone pays.

use loco_rs::prelude::*;

use crate::{billing, settings::Settings};

pub struct StripeSetup;

#[async_trait]
impl Task for StripeSetup {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "stripe:setup".to_string(),
            detail: "Create or update the Stripe products, prices and portal configuration.\nUsage:\ncargo loco task \
                     stripe:setup"
                .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, _vars: &task::Vars) -> Result<()> {
        let settings = Settings::from_context(ctx)?;
        let stripe =
            settings.stripe.as_ref().ok_or_else(|| Error::string("Stripe isn't configured (STRIPE_SECRET_KEY)"))?;
        let catalog = billing::ensure_catalog(stripe).await?;
        println!(
            "Team price {}, credit pack price {}, portal configuration {}",
            catalog.team_price, catalog.pack_price, catalog.portal_configuration
        );
        Ok(())
    }
}
