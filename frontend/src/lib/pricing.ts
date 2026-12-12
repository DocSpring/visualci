// The prices and credit costs the landing page shows, from pricing.json: app/tests/pricing_catalogue.rs writes it from
// the app's plans and costs, so they're written once (sc-12361). The Markdown pages use scripts/pricing.mjs.
import pricing from './pricing.json'
import { n } from './format'

const dollars = (cents: number) => `$${n(cents / 100)}`

export const PRICES = {
  freeCredits: n(pricing.free.included_credits),
  teamPrice: dollars(pricing.team.price_cents),
  teamCredits: n(pricing.team.included_credits),
  packPrice: dollars(pricing.pack.price_cents),
  packCredits: n(pricing.pack.credits),
  openSourcePool: n(pricing.open_source_pool),
  credits: pricing.credits,
}
