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

  it('a page that only grew taller boxes the change and the strip apart', () => {
    // visualcihq/latexjs build 3: 4 px taller. A stored diff from before 9 Dec 2026 merged the strip into one box with
    // the change above it; one from after has the strip's box first.
    const regions = [
      { x: 0, y: 320, width: 2000, height: 52 },
      { x: 496, y: 224, width: 176, height: 32 },
    ]
    const taller = (regions: DiffResult['regions']) =>
      ({ ...page, base_size: [2000, 368], head_size: [2000, 372], diff: { ...diff, width: 2000, height: 372, regions } }) as unknown as PageRow
    const drawn = (p: PageRow, size?: [number, number]) => {
      const { container } = render(<Regions page={p} style="boxes" size={size} />)
      return [...container.querySelectorAll<HTMLElement>('.regions-boxes .region')].map((r) => `${r.style.top} ${r.style.height}`)
    }
    const at = (h: number, y: number, height: number) => `${(y / h) * 100}% ${(height / h) * 100}%`
    for (const p of [taller(regions), taller([{ x: 0, y: 368, width: 2000, height: 4 }, { x: 0, y: 320, width: 2000, height: 48 }, regions[1]])]) {
      // The taller side: the strip's box, then the change's, stopping where the strip starts.
      expect(drawn(p, [2000, 372])).toEqual([at(372, 368, 4), at(372, 320, 48), at(372, 224, 32)])
      // The shorter side has no strip.
      expect(drawn(p, [2000, 368])).toEqual([at(368, 320, 48), at(368, 224, 32)])
    }
  })

  it('a masked strip has no box', () => {
    const masked = {
      ...page,
      base_size: [2000, 368],
      head_size: [2000, 372],
      diff: { ...diff, width: 2000, height: 372, regions: [{ x: 496, y: 224, width: 176, height: 32 }] },
    } as unknown as PageRow
    const { container } = render(<Regions page={masked} style="boxes" size={[2000, 372]} />)
    expect(container.querySelectorAll('.regions-boxes .region')).toHaveLength(1)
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
