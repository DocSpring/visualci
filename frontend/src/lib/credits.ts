import { n } from './format'

/** A staff override of an organization's monthly credits, while it applies (`usage.credit_override`). */
export type CreditOverride = { credits: number; until: string; label: string }

const day = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC' })

/** `2027-06-01` → "1 Jun 2027": the override's last day, a UTC date. */
export const calendarDate = (ymd: string) => day.format(new Date(`${ymd}T00:00:00Z`))

/** "Open source sponsorship: 3,000,000 a month until 1 Jun 2027, then 25,000." */
export function overrideLine(o: CreditOverride, planCredits: number) {
  return `${o.label}: ${n(o.credits)} a month until ${calendarDate(o.until)}, then ${n(planCredits)}.`
}
