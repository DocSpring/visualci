import type { PageRow } from '../api/types'
import type { Tone } from '../components/ui'

/** The page's pill. A page whose PDF changed but draws the same pixels (only its text, such as an invisible OCR layer,
 * or something else that draws nothing) is unchanged: it says what differed, not "changed". */
export function opLabel(p: PageRow) {
  if (p.op === 'changed') {
    if (p.state === 'variant') return 'variant'
    if (p.state === 'ignored') return 'ignored'
    if (p.state === 'within_threshold') return 'in threshold'
    if (p.state === 'masked') return 'masked'
    if (p.state === 'unchanged') return p.text_diff.some((l) => l.tag !== ' ') ? 'text changed' : 'same pixels'
    return 'changed'
  }
  return p.op
}

const opTone: Record<PageRow['op'], Tone> = { changed: 'changed', inserted: 'added', removed: 'removed', unchanged: 'neutral' }

/** The page's operation as shown: a changed page that draws the same pixels shows as unchanged. */
export function shownOp(p: PageRow): PageRow['op'] {
  return p.op === 'changed' && p.state === 'unchanged' ? 'unchanged' : p.op
}

export function pageTone(p: PageRow): Tone {
  return opTone[shownOp(p)]
}
