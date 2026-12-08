import type { PageRow } from '../api/types'
import type { Tone } from '../components/ui'
import { n } from './format'

const textDiffers = (p: PageRow) => p.text_diff.some((l) => l.tag !== ' ')

/** The page's pill. A page whose PDF changed but draws the same pixels says what differed: "text changed" (a change to
 * review, such as an invisible OCR layer redone; builds before 8 Dec 2026 called it unchanged) or "same pixels". */
export function opLabel(p: PageRow) {
  if (p.op === 'changed') {
    if (p.state === 'changed' && !p.diff && textDiffers(p)) return 'text changed'
    if (p.state === 'changed' && p.diff?.size_changed) return 'size changed'
    if (p.state === 'variant') return 'variant'
    if (p.state === 'ignored') return 'ignored'
    if (p.state === 'within_threshold') return 'in threshold'
    if (p.state === 'masked') return 'masked'
    if (p.state === 'within_tolerance') return 'within tolerance'
    if (p.state === 'unchanged') return textDiffers(p) ? 'text changed' : 'same pixels'
    return 'changed'
  }
  return p.op
}

/** The page's pill with, for a page within tolerance, how close it came: "within tolerance · 37 px of 200", or
 * "· 0.29% of 0.5%" when the limit is a percentage (sc-10700). */
export function pillLabel(p: PageRow) {
  const d = p.diff
  if (p.state !== 'within_tolerance' || !d || !p.max_changed) return opLabel(p)
  return `within tolerance · ${toleranceAmount(d.changed_pixels, d.changed_fraction, p.max_changed)}`
}

/** Changed pixels against a `max_changed` limit: "37 px of 200", or "0.29% of 0.5%". */
function toleranceAmount(pixels: number, fraction: number, limit: string) {
  if (limit.endsWith('%')) return `${Number((fraction * 100).toPrecision(2))}% of ${limit}`
  return `${n(pixels)} px of ${n(Number.parseInt(limit, 10))}`
}

const opTone: Record<PageRow['op'], Tone> = { changed: 'changed', inserted: 'added', removed: 'removed', unchanged: 'neutral' }

/** The page's operation as shown: a changed page that draws the same pixels shows as unchanged. */
export function shownOp(p: PageRow): PageRow['op'] {
  return p.op === 'changed' && p.state === 'unchanged' ? 'unchanged' : p.op
}

export function pageTone(p: PageRow): Tone {
  if (p.state === 'within_tolerance') return 'info'
  return opTone[shownOp(p)]
}

/** The pixels changed on the pages `max_changed` let through, or undefined when it let none through. */
export function toleratedPixels(pages: PageRow[]): number | undefined {
  const tolerated = pages.filter((p) => p.state === 'within_tolerance')
  return tolerated.length ? tolerated.reduce((sum, p) => sum + (p.diff?.changed_pixels ?? 0), 0) : undefined
}

/** " page 3" for a PDF's page, nothing for an image (alt text and labels read "name, base"). */
export function pageWords(p: PageRow, kind: string) {
  return kind === 'image' ? '' : ` ${pageTitle(p).toLowerCase()}`
}

export function pageTitle(p: PageRow) {
  const b = p.base_index != null ? p.base_index + 1 : null
  const h = p.head_index != null ? p.head_index + 1 : null
  if (p.op === 'inserted') return `Page ${h}`
  if (p.op === 'removed') return `Page ${b}`
  return b === h ? `Page ${h}` : `Page ${b} → ${h}`
}
