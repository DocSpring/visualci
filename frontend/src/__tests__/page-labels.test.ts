import { describe, expect, it } from 'vitest'
import { opLabel, pageTone } from '../lib/pageLabels'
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
