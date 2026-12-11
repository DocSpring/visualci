// An organization's credits: its plan's allowance, the open source pool and packs (split out of types.ts).
import type { CreditOverride, Quota } from '../lib/credits'
import type { Plan } from './types'

/** A prepaid pack of credits, used after the month's allowance. */
export type CreditPack = { credits: number; price_cents: number; reload_below: number }

/** Credits for each kind of work a build does. */
export type CreditRates = { snapshot_check: number; text_diff: number; image_diff: number; rendered_page: number }

/** An organization's plan and this month's credits. */
export type Usage = {
  plan: Plan
  credits_this_month: number
  included_credits: number
  pack_credits: number
  credit_pack: CreditPack
  auto_reload_packs: number
  reloads_this_month: number
  rates: CreditRates
  renews_at: string | null
  out_of_credits: boolean
  /** The Staff plan: no allowance or limit. */
  unlimited?: boolean
  /** A failed payment, to fix in Stripe's portal. */
  billing_problem?: string | null
  /** Automatic reloads stopped after a failed payment, until an admin saves the limit again. */
  reloads_paused?: boolean
  /** The open source pool: open source projects use it before the plan. */
  open_source: { pool: number; used: number; projects: number }
  /** The quotas to show, in order (domain/quotas.rs): only the pool for an organization with only open source projects
   * (and the plan once they draw on it), only the plan for private projects, both for both and for a newcomer. */
  quotas: Quota[]
  /** Live projects that draw on the plan: every one that isn't open source. */
  plan_projects: number
  /** Which projects draw on which quota, this month's credits in each, in a sentence (the MCP server's too). */
  summary: string
  /** Staff raised the monthly credits, until a date or with no end date: `included_credits` is this while it applies. */
  credit_override?: CreditOverride
}

/** This month's credits for one project, and how many came from the open source pool. */
export type ProjectUsage = {
  project: string
  name: string
  open_source: boolean
  /** Deleted this month: what it used still counts. */
  deleted: boolean
  credits: number
  open_source_credits: number
}
