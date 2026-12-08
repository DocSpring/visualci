import { describe, expect, it } from 'vitest'
import { render } from '@testing-library/react'
import { Regions, regionsOn } from '../components/Regions'
import type { DiffResult, PageRow } from '../api/types'

// A page whose width changed draws no boxes (Nathan, 8 Dec 2026): a page laid out again (Letter to A4) has no pixel
// diff worth marking, and a diff from before then still has a region over the whole page. This one, like
// visualcihq/gotenberg build 6's CSV page, has the whole-page box and small ones inside it.
const diff: DiffResult = {
  width: 1190,
  height: 1637,
  size_changed: true,
  changed_pixels: 166551,
  changed_fraction: 0.0855,
  anti_aliased_pixels: 0,
  regions: [
    { x: 0, y: 0, width: 1190, height: 1637 },
    { x: 560, y: 1408, width: 64, height: 32 },
  ],
  fingerprint: '',
  masked: [],
  masked_pixels: 0,
}
const page = { position: 0, op: 'changed', state: 'changed', diff, base_size: [1190, 1540], head_size: [1157, 1637] } as unknown as PageRow

describe('changed regions on a page whose size changed', () => {
  it('draws none when the width changed, in any style, on either side or the canvas', () => {
    for (const style of ['boxes', 'outline', 'dim'] as const) {
      for (const size of [[1190, 1540], [1157, 1637], undefined] as ([number, number] | undefined)[]) {
        const { container } = render(<Regions page={page} style={style} size={size} />)
        expect(container.querySelector('.regions'), `${style} ${size}`).toBeNull()
      }
    }
  })

  it('a page that only grew taller boxes its rows both images have, never the strip', () => {
    // visualcihq/latexjs build 3: 4 px taller. A stored diff from before 9 Dec 2026 also boxed the new strip.
    const taller = {
      ...page,
      base_size: [2000, 368],
      head_size: [2000, 372],
      diff: {
        ...diff,
        width: 2000,
        height: 372,
        regions: [
          { x: 0, y: 320, width: 2000, height: 52 },
          { x: 496, y: 224, width: 176, height: 32 },
        ],
      },
    } as unknown as PageRow
    for (const size of [[2000, 372], [2000, 368], undefined] as ([number, number] | undefined)[]) {
      const { container } = render(<Regions page={taller} style="boxes" size={size} />)
      const drawn = [...container.querySelectorAll<HTMLElement>('.regions-boxes .region')].map((r) => r.style.top + ' ' + r.style.height)
      const h = size?.[1] ?? 372
      // The bottom region stops at row 368, where the strip starts.
      expect(drawn, `${size}`).toEqual([`${(320 / h) * 100}% ${(48 / h) * 100}%`, `${(224 / h) * 100}% ${(32 / h) * 100}%`])
    }
  })

  it('a page that kept its size still has its boxes', () => {
    const kept = { ...page, diff: { ...diff, size_changed: false, regions: [diff.regions[1]] } } as PageRow
    const { container } = render(<Regions page={kept} style="boxes" size={[1190, 1637]} />)
    expect(container.querySelectorAll('.regions-boxes .region')).toHaveLength(1)
  })
})

describe('regionsOn', () => {
  it('keeps regions inside the image as they are', () => {
    expect(regionsOn([{ x: 10, y: 10, width: 20, height: 20 }], [100, 100])).toEqual([{ x: 10, y: 10, width: 20, height: 20 }])
  })

  it('cuts a region at the right and bottom edges, and drops one outside', () => {
    expect(
      regionsOn(
        [
          { x: 90, y: 90, width: 20, height: 20 },
          { x: 120, y: 0, width: 10, height: 10 },
        ],
        [100, 100],
      ),
    ).toEqual([{ x: 90, y: 90, width: 10, height: 10 }])
  })
})
