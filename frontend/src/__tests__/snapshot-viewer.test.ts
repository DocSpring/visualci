import { describe, expect, it } from 'vitest'
import { showsViewer } from '../lib/snapshotModes'

// The snapshot page's view modes, zoom and highlight are for pages: a PDF with none on either side (an encrypted one,
// sc-10424) shows only its note and the review buttons.
describe('the snapshot viewer controls', () => {
  it('show for a document or image with pages', () => {
    expect(showsViewer(false, 1)).toBe(true)
    expect(showsViewer(false, 12)).toBe(true)
  })
  it('hide when neither side has pages', () => {
    expect(showsViewer(false, 0)).toBe(false)
  })
  it('hide for a text snapshot, which has its own view', () => {
    expect(showsViewer(true, 1)).toBe(false)
  })
})
