import { describe, expect, it } from 'vitest'
import { render } from '@testing-library/react'
import { Overlays } from '../components/Regions'
import { RegionCount, describeFaint } from '../components/FaintAreas'
import type { DiffResult, PageRow } from '../api/types'

// docspring/fleetlayer build 2798 (sc-11840): a text box's fill changed under the threshold at every pixel, found as one
// faint area, its pixels boxed as changed.
const diff: DiffResult = {
  width: 1078,
  height: 2399,
  size_changed: false,
  changed_pixels: 107_520,
  changed_fraction: 0.04,
  anti_aliased_pixels: 0,
  regions: [{ x: 64, y: 1456, width: 960, height: 112 }],
  fingerprint: '',
  masked: [],
  masked_pixels: 0,
  faint: [{ x: 64, y: 1456, width: 960, height: 112 }],
}
const page = { position: 0, op: 'changed', state: 'changed', diff } as unknown as PageRow

describe('faint areas', () => {
  it('are outlined and labelled with no box filling them, and hidden with highlights off', () => {
    const { container } = render(<Overlays page={page} style="boxes" />)
    const area = container.querySelector<HTMLElement>('.faint-area')
    expect(area?.style.top).toBe(`${(1456 / 2399) * 100}%`)
    expect(area?.textContent).toBe('faint')
    expect(container.querySelectorAll('.region')).toHaveLength(0)
    // A region outside the area is still boxed
    const mixed = { ...page, diff: { ...diff, regions: [...diff.regions, { x: 0, y: 0, width: 32, height: 16 }] } } as PageRow
    expect(render(<Overlays page={mixed} style="boxes" />).container.querySelectorAll('.region')).toHaveLength(1)
    expect(render(<Overlays page={page} style="off" />).container.querySelector('.faint-area')).toBeNull()
  })

  it('are described as the build summary says', () => {
    expect(describeFaint(diff)).toBe('a faint change across 960 × 112 px')
    expect(describeFaint({ ...diff, faint: [diff.faint![0], diff.faint![0]] })).toBe('faint changes across 2 areas')
    expect(describeFaint({ ...diff, faint: undefined })).toBeNull()
  })

  it('are counted once in the counts line', () => {
    const count = (d: Partial<DiffResult>) => render(<RegionCount diff={{ ...diff, ...d }} />).container.textContent
    const other = { x: 0, y: 0, width: 32, height: 16 }
    const second = { x: 64, y: 1700, width: 960, height: 112 }
    expect(count({})).toBe('a faint change across 960 × 112 px')
    expect(count({ regions: [diff.regions[0], second], faint: [diff.faint![0], second] })).toBe('2 faint areas')
    expect(count({ regions: [other, diff.regions[0], second], faint: [diff.faint![0], second] })).toBe('3 regions, 2 of them faint')
    expect(count({ regions: [other, other], faint: [] })).toBe('2 regions')
    expect(count({ regions: [], faint: [] })).toBe('')
  })
})
