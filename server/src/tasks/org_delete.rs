//! `cargo loco task org:delete org:<slug>`: delete an empty organization (a test or a mistake) and its Stripe customer.
//! It refuses an organization with projects, a subscription or any Stripe invoice: those have data or money attached
//! and need a person's decision, not a task.

use loco_rs::prelude::*;

use crate::{billing, models::organizations, settings::Settings};

pub struct OrgDelete;

#[async_trait]
impl Task for OrgDelete {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "org:delete".to_string(),
            detail: "Delete an empty organization and its Stripe customer.\nUsage:\ncargo loco task org:delete \
                     org:checkout-test"
                .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let slug = vars.cli_arg("org").map_err(|_| Error::string("org is required"))?;
        let org = organizations::Model::find_by_slug(&ctx.db, slug)
            .await
            .map_err(|_| Error::string(&format!("no organization {slug}")))?;
        let projects = crate::models::projects::Model::for_organization(&ctx.db, org.id).await?;
        if !projects.is_empty() {
            return Err(Error::string(&format!("{slug} has {} projects; not deleting it", projects.len())));
        }
        if org.stripe_subscription_id.is_some() {
            return Err(Error::string(&format!("{slug} has a Stripe subscription; not deleting it")));
        }
        if let Some(customer) = &org.stripe_customer_id {
            let settings = Settings::from_context(ctx)?;
            let stripe = settings
                .stripe
                .as_ref()
                .ok_or_else(|| Error::string("the organization has a Stripe customer, but Stripe isn't configured"))?;
            let subs_path = format!("subscriptions?customer={customer}&status=all&limit=1");
            let subs = billing::stripe_request(stripe, reqwest::Method::GET, &subs_path, &[], None).await?;
            let invoices_path = format!("invoices?customer={customer}&limit=1");
            let invoices = billing::stripe_request(stripe, reqwest::Method::GET, &invoices_path, &[], None).await?;
            let has = |v: &serde_json::Value| v["data"].as_array().is_some_and(|d| !d.is_empty());
            if has(&subs) || has(&invoices) {
                return Err(Error::string(&format!("{customer} has subscriptions or invoices; not deleting it")));
            }
            billing::stripe_request(stripe, reqwest::Method::DELETE, &format!("customers/{customer}"), &[], None)
                .await?;
            println!("deleted Stripe customer {customer}");
        }
        org.into_active_model().delete(&ctx.db).await?;
        println!("deleted organization {slug}");
        Ok(())
    }
}
