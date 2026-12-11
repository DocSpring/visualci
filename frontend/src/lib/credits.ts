import { n } from './format'

/** A staff override of an organization's monthly credits, while it applies (`usage.credit_override`). `until` is null
 * when it has no end date. */
export type CreditOverride = { credits: number; until: string | null; label: string }

const day = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC' })

/** `2027-06-01` → "1 Jun 2027": the override's last day, a UTC date. */
export const calendarDate = (ymd: string) => day.format(new Date(`${ymd}T00:00:00Z`))

/** "Open source sponsorship: 3,000,000 a month until 1 Jun 2027, then 25,000.", or with no end date "Open source
 * sponsorship: 3,000,000 a month." */
export function overrideLine(o: CreditOverride, planCredits: number) {
  if (!o.until) return `${o.label}: ${n(o.credits)} a month.`
  return `${o.label}: ${n(o.credits)} a month until ${calendarDate(o.until)}, then ${n(planCredits)}.`
}

/** Which of an organization's two monthly quotas a page shows (`usage.quotas`, the server's rule in domain/quotas.rs):
 * the plan's credits, the open source pool, or both, in that order. */
export type Quota = 'plan' | 'open_source'

type QuotaUsage = { plan: { name: string }; plan_projects: number; open_source: { projects: number } }

/** Only open source projects, so the plan's credits pay just for what's past the pool. */
export const poolOnly = (u: QuotaUsage) => u.plan_projects === 0 && u.open_source.projects > 0

/** Each quota's name, the same on the dashboard and the billing page: which projects draw on it. */
export function quotaTitle(q: Quota, u: QuotaUsage) {
  if (q === 'open_source') return 'Open source projects'
  return poolOnly(u) ? `${u.plan.name} plan credits` : 'Private projects'
}

/** A count of projects: "1 project", "3 projects". */
export const projectCount = (count: number) => `${n(count)} ${count === 1 ? 'project' : 'projects'}`
