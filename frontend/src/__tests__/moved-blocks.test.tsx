import { describe, expect, it } from 'vitest'
import { render } from '@testing-library/react'
import { Overlays } from '../components/Regions'
import { MovedHint } from '../components/MovedBlocks'
import type { DiffResult, PageRow } from '../api/types'

// visualcihq/latexjs build 3: a line 4 px taller pushed the rest of the page down, found as one moved block, with the
// one real change above it boxed (sc-9079).
const diff: DiffResult = {
  width: 2000,
  height: 372,
  size_changed: true,
  changed_pixels: 410,
  changed_fraction: 0.0006,
  anti_aliased_pixels: 0,
  regions: [{ x: 496, y: 224, width: 176, height: 32 }],
  fingerprint: '',
  masked: [],
  masked_pixels: 0,
  moved: [{ x: 438, y: 246, width: 1124, height: 126, dy: 4 }],
}
const page = { position: 0, op: 'changed', state: 'changed', diff, base_size: [2000, 368], head_size: [2000, 372] } as unknown as PageRow

const blocks = (side?: 'base', size?: [number, number]) => {
  const { container } = render(<Overlays page={page} style="boxes" size={size} side={side} />)
  return [...container.querySelectorAll<HTMLElement>('.moved-block')].map((b) => ({ top: b.style.top, label: b.textContent }))
}

describe('moved blocks', () => {
  it('are outlined with how far they moved, where they are now and on the baseline where they were', () => {
    expect(blocks()).toEqual([{ top: `${(246 / 372) * 100}%`, label: '↓ 4 px' }])
    expect(blocks('base', [2000, 368])).toEqual([{ top: `${(242 / 368) * 100}%`, label: '↓ 4 px' }])
  })

  it('give a block that moved by a fraction of a pixel its fraction', () => {
    // visualcihq/visualci-feature-sheet build 5: a rule removed, the rest up 23.375 px (sc-12478)
    const up = { ...page, diff: { ...diff, moved: [{ ...diff.moved![0], dy: -23, fraction: -3 }] } } as PageRow
    const { container } = render(<Overlays page={up} style="boxes" />)
    expect(container.querySelector('.moved-block')?.textContent).toBe('↑ 23.4 px')
  })

  it('label a block at the image top from its bottom corner', () => {
    const top = { ...page, diff: { ...diff, moved: [{ ...diff.moved![0], y: 0 }] } } as PageRow
    const { container } = render(<Overlays page={top} style="boxes" />)
    expect(container.querySelector('.moved-block')?.className).toBe('moved-block moved-block-at-top')
    expect(render(<Overlays page={page} style="boxes" />).container.querySelector('.moved-block')?.className).toBe('moved-block')
  })

  it('are drawn beside the boxes, not as one', () => {
    const { container } = render(<Overlays page={page} style="boxes" />)
    expect(container.querySelectorAll('.region')).toHaveLength(1)
    expect(container.querySelectorAll('.moved-block')).toHaveLength(1)
  })

  it('show nothing with highlights off, and the legend names them', () => {
    const { container } = render(<Overlays page={page} style="off" />)
    expect(container.querySelector('.moved-block')).toBeNull()
    expect(render(<MovedHint diff={diff} />).container.textContent).toBe('1 moved block')
    expect(render(<MovedHint diff={{ ...diff, moved: [] }} />).container.textContent).toBe('')
  })
})
