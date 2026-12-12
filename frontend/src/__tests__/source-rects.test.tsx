import { describe, expect, it } from 'vitest'
import { render } from '@testing-library/react'
import { SourceRects, SourceRectsContext, sourceRectsOf, type SourceRectsShown } from '../components/SourceRects'
import type { Highlight } from '../components/Regions'
import { hovered } from './hover'

// A landing page (visualci.yml `derived`) showing the app's home screen at its top-left and settings at its right.
const rects = [
  { x: 0, y: 0, width: 400, height: 300, source: 'app/home' },
  { x: 600, y: 100, width: 200, height: 300, source: 'app/settings' },
]

function drawn(shown: SourceRectsShown, highlight: Highlight) {
  const { container } = render(
    <SourceRectsContext.Provider value={shown}>
      <SourceRects size={[800, 600]} highlight={highlight} />
    </SourceRectsContext.Provider>,
  )
  return [...container.querySelectorAll<HTMLElement>('.source-rect')]
}

describe("a derived picture's sources", () => {
  it('shows on an added or moved picture, and on a changed one only with Boxes', () => {
    expect(sourceRectsOf({ state: 'added', derived_rects: rects }, false)?.when).toBe('always')
    expect(sourceRectsOf({ state: 'changed', derived_rects: rects }, true)?.when).toBe('always')
    expect(sourceRectsOf({ state: 'changed', derived_rects: rects }, false)?.when).toBe('boxes')
    expect(sourceRectsOf({ state: 'unchanged', derived_rects: rects }, false)).toBeNull()
    expect(sourceRectsOf({ state: 'added', derived_rects: null }, false)).toBeNull()
  })

  it("outlines each in the image's pixels, with its source's name on hovering it and nothing over the image", () => {
    const boxes = drawn({ rects, when: 'always' }, 'off')
    expect(boxes.map((b) => b.textContent)).toEqual(['', ''])
    expect(boxes[1].style.left).toBe('75%')
    expect(boxes[1].style.top).toBe('16.666666666666664%')
    expect(boxes[1].style.width).toBe('25%')
    expect(boxes[1].style.height).toBe('50%')
    expect(hovered(boxes[1])).toBe('app/settings')
  })

  it("leaves a changed picture's to the Boxes highlight", () => {
    expect(drawn({ rects, when: 'boxes' }, 'boxes')).toHaveLength(2)
    expect(drawn({ rects, when: 'boxes' }, 'outline')).toHaveLength(0)
    expect(drawn(null, 'boxes')).toHaveLength(0)
  })
})
