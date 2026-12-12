import { describe, expect, it } from 'vitest'
import { opLabel, pageCount, pageCountOf, pageTone, pillLabel, shownOp, startsCollapsed } from '../lib/pageLabels'
import type { PageRow, TextLine } from '../api/types'

const page = (state: PageRow['state'], text_diff: TextLine[] = []): PageRow => ({
  position: 0,
  op: 'changed',
  state,
  head_index: 0,
  base_index: 0,
  head_url: 'https://blobs.test/head.png',
  base_url: 'https://blobs.test/base.png',
  overlay_url: null,
  expired: false,
  base_size: [800, 1600],
  head_size: [800, 1600],
  diff: null,
  text_diff,
})

// A PDF page whose fingerprint changed but whose pixels didn't (DocSpring/visualci#474): two scans with different OCR
// text, an invisible text layer, render the same. Other text is a change to review, with no pixel diff; the same text
// is unchanged. Either way the page says what differed. The server sends such a page with its text diff
// (app/tests/page_positions.rs checks that).
const ocrRedone: TextLine[] = [
  { tag: '-', text: 'OCR text one', base_line: 3 },
  { tag: '+', text: 'OCR text two', head_line: 3 },
]

describe('a changed page that draws the same pixels', () => {
  it('says its text changed, as a change, when its text differs', () => {
    const p = page('changed', ocrRedone)
    expect(opLabel(p)).toBe('text changed')
    expect(pageTone(p)).toBe('changed')
  })

  it('says its text changed on a build from before text changes were reviewed', () => {
    const p = page('unchanged', ocrRedone)
    expect(opLabel(p)).toBe('text changed')
    expect(pageTone(p)).toBe('neutral')
  })

  it('says its pixels are the same when its text is too', () => {
    const p = page('unchanged', [{ tag: ' ', text: 'Visible', base_line: 1, head_line: 1 }])
    expect(opLabel(p)).toBe('same pixels')
    expect(pageTone(p)).toBe('neutral')
  })

  it('a page whose pixels changed still says changed', () => {
    const p = page('changed')
    expect(opLabel(p)).toBe('changed')
    expect(pageTone(p)).toBe('changed')
  })
})

// The two page actions' results read differently: a page drawn exactly like an accepted version, and a change in places
// a reviewer always ignores ("Also accept this version", "Always ignore changes here").
describe('a page a review left in place', () => {
  it('says it matches an accepted version, or that it was ignored', () => {
    expect(opLabel(page('variant'))).toBe('matches an accepted version')
    expect(opLabel(page('ignored'))).toBe('ignored')
  })
})

// A page within tolerance says how close it came to the limit (sc-10700): in pixels, or as a share of the page.
describe('a page within tolerance', () => {
  const diff = (changed_pixels: number, changed_fraction: number) => ({
    width: 800, height: 1600, size_changed: false, changed_pixels, changed_fraction, anti_aliased_pixels: 0,
    regions: [], fingerprint: 'f', masked: [], masked_pixels: 0,
  })
  it('gives its changed pixels against a pixel limit', () => {
    const p = { ...page('within_tolerance'), diff: diff(1234, 0.001), max_changed: '2000px' }
    expect(pillLabel(p)).toBe('within tolerance · 1,234 px of 2,000')
  })
  it('gives its share of the page against a percentage', () => {
    const p = { ...page('within_tolerance'), diff: diff(3712, 0.0029), max_changed: '0.5%' }
    expect(pillLabel(p)).toBe('within tolerance · 0.29% of 0.5%')
  })
  it("says when the limit is a screenshot's default", () => {
    const p = { ...page('within_tolerance'), diff: diff(1, 0.000002), max_changed: '4px', max_changed_default: true }
    expect(pillLabel(p)).toBe('within tolerance · 1 px of 4, the default')
  })
  it('says only "within tolerance" when the limit is unknown, and other pages keep their label', () => {
    expect(pillLabel({ ...page('within_tolerance'), diff: diff(5, 0.001) })).toBe('within tolerance')
    expect(pillLabel(page('masked'))).toBe('masked')
  })
})

// A document's header says how many pages need review, in English (sc-10700's follow-up), worded as the build's list
// words it: a page within tolerance or masked differs but needs none.
describe('the header page count', () => {
  const at = (state: PageRow['state'], op: PageRow['op'] = 'changed'): PageRow => ({ ...page(state), op })
  it('one page', () => {
    expect(pageCount([at('changed')])).toBe('1 page changed')
    expect(pageCount([at('within_tolerance')])).toBe('1 page within tolerance')
    expect(pageCount([at('masked')])).toBe('1 page')
  })
  it('a document', () => {
    expect(pageCount([at('changed'), at('changed'), at('unchanged', 'unchanged')])).toBe('2 of 3 pages changed')
    expect(pageCount([at('changed'), at('unchanged', 'unchanged'), at('unchanged', 'unchanged')])).toBe('1 of 3 pages changed')
    expect(pageCount([at('within_tolerance'), at('within_tolerance'), at('unchanged', 'unchanged')])).toBe('2 of 3 pages within tolerance')
    expect(pageCount([at('changed'), at('within_tolerance'), at('unchanged', 'unchanged')])).toBe('1 of 3 pages changed, 1 within tolerance')
    expect(pageCount([at('changed', 'inserted'), at('unchanged', 'unchanged')])).toBe('1 of 2 pages changed')
    expect(pageCount([at('masked'), at('unchanged', 'unchanged')])).toBe('2 pages')
  })
  it('a document `pages` in visualci.yml narrowed (sc-12360)', () => {
    const skipped = (op: PageRow['op']) => at('not_compared', op)
    expect(pageCount([at('changed'), skipped('changed'), skipped('inserted'), at('unchanged', 'unchanged')])).toBe(
      '1 of 4 pages changed, 2 not compared',
    )
    expect(pageCount([skipped('changed'), at('unchanged', 'unchanged')])).toBe('1 of 2 pages not compared')
    expect(pageCount([at('within_tolerance'), skipped('changed'), at('unchanged', 'unchanged')])).toBe(
      '1 of 3 pages within tolerance, 1 not compared',
    )
    // The build page's row, from the counts alone, says what the snapshot page's header says
    expect(pageCountOf({ total: 4, differ: 1, tolerated: 0, skipped: 2 })).toBe('1 of 4 pages changed, 2 not compared')
    expect(opLabel(skipped('inserted'))).toBe('not compared')
    expect(pageTone(skipped('changed'))).toBe('neutral')
    expect(shownOp(skipped('inserted'))).toBe('unchanged')
  })
})

// A page that shows no change starts folded when another page has one, so the first page open is the change (the
// homepage's PDF shot opened on a masked page, with the boxed change below the crop: Nathan, 11 Dec 2026).
describe('which pages start folded', () => {
  const at = (state: PageRow['state'], op: PageRow['op'] = 'changed'): PageRow => ({ ...page(state), op })

  it('folds unchanged, masked and ignored pages beside a change', () => {
    const pages = [at('masked'), at('ignored'), at('unchanged', 'unchanged'), at('changed')]
    expect(pages.map((p) => startsCollapsed(p, pages))).toEqual([true, true, true, false])
  })

  it('keeps every page open when none has a change to look at', () => {
    const pages = [at('masked'), at('unchanged', 'unchanged')]
    expect(pages.map((p) => startsCollapsed(p, pages))).toEqual([false, false])
  })

  it('keeps faint, tolerated and inserted pages open: each is something to look at', () => {
    const pages = [at('within_threshold'), at('within_tolerance'), at('changed', 'inserted'), at('masked')]
    expect(pages.map((p) => startsCollapsed(p, pages))).toEqual([false, false, false, true])
  })
})
