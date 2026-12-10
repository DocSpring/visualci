/** A project on the homepage's "Used in CI by" row (components/TrustedBy.tsx), as the site build gives it
 * (scripts/trusted-by.mjs): its GitHub star count read at build time, never from the visitor's browser. */
export type TrustedProject = { name: string; url: string; logo: string | null; stars: number | null }

/** A star count as the row shows it: only from 1,000, rounded to one decimal (4.1k, 12.3k, 120k, 1.2M). */
export function formatStars(stars: number | null): string | null {
  if (stars == null || stars < 1000) return null
  const [n, unit] = stars >= 999_950 ? [stars / 1_000_000, 'M'] : [stars / 1000, 'k']
  return `${n >= 100 ? Math.round(n) : Math.round(n * 10) / 10}${unit}`
}
