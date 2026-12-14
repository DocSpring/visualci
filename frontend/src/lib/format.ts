const rtf = new Intl.RelativeTimeFormat('en', { numeric: 'auto' })
const units: [Intl.RelativeTimeFormatUnit, number][] = [
  ['year', 31536000],
  ['month', 2592000],
  ['week', 604800],
  ['day', 86400],
  ['hour', 3600],
  ['minute', 60],
]

export function timeAgo(iso: string | null | undefined): string {
  if (!iso) return 'never'
  const seconds = (new Date(iso).getTime() - Date.now()) / 1000
  for (const [unit, size] of units) {
    if (Math.abs(seconds) >= size) return rtf.format(Math.round(seconds / size), unit)
  }
  return 'just now'
}

const dateTime = new Intl.DateTimeFormat('en', { dateStyle: 'medium', timeStyle: 'short' })
export const fullDate = (iso: string) => dateTime.format(new Date(iso))
const dateOnly = new Intl.DateTimeFormat('en', { dateStyle: 'medium' })
/** "Dec 1, 2026": a day whose time tells nothing (an invoice's). */
export const fullDay = (iso: string) => dateOnly.format(new Date(iso))

const num = new Intl.NumberFormat('en')
export const n = (v: number) => num.format(v)

export const money = (cents: number, currency = 'usd') =>
  new Intl.NumberFormat('en', {
    style: 'currency',
    currency: currency.toUpperCase(),
    maximumFractionDigits: cents % 100 ? 2 : 0,
  }).format(cents / 100)

export const shortSha = (sha: string) => sha.slice(0, 7)

export function percent(fraction: number): string {
  if (fraction === 0) return '0%'
  const p = fraction * 100
  if (p < 0.01) return '<0.01%'
  return `${p < 1 ? p.toFixed(2) : p.toFixed(1)}%`
}

export const plural = (count: number, one: string, many = `${one}s`) => `${n(count)} ${count === 1 ? one : many}`

/** A slug from a display name: lowercase letters, digits and dashes. */
export const slugify = (s: string) =>
  s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 60)
