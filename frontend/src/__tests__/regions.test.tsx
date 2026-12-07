import { describe, expect, it } from 'vitest'
import { render } from '@testing-library/react'
import { Regions, regionsOn } from '../components/Regions'
import type { DiffResult, PageRow } from '../api/types'

// A screenshot that grew 4 px taller, like visualcihq/latexjs build 3: the canvas is the taller head's size, and the
// bottom region covers the strip only the head has.
const diff: DiffResult = {
  width: 2000,
  height: 372,
  size_changed: true,
  changed_pixels: 13811,
  changed_fraction: 0.0186,
  anti_aliased_pixels: 0,
  regions: [
    { x: 0, y: 320, width: 2000, height: 52 },
    { x: 496, y: 224, width: 176, height: 32 },
    { x: 0, y: 368, width: 100, height: 4 },
  ],
  fingerprint: '',
  masked: [],
  masked_pixels: 0,
}
const page = { position: 0, op: 'changed', state: 'changed', diff, base_size: [2000, 368], head_size: [2000, 372] } as unknown as PageRow

const boxes = (el: HTMLElement) => [...el.querySelectorAll<HTMLElement>('.regions-boxes .region')].map((r) => r.style.cssText)

describe('changed regions on a page whose size changed', () => {
  it('draws boxes on the larger side in its own pixels', () => {
    const { container } = render(<Regions page={page} style="boxes" size={[2000, 372]} />)
    expect(boxes(container)).toHaveLength(3)
    expect(boxes(container)[0]).toBe(`left: 0%; top: ${(320 / 372) * 100}%; width: 100%; height: ${(52 / 372) * 100}%;`)
  })

  it('cuts regions to the smaller side and leaves out what it has none of', () => {
    const { container } = render(<Regions page={page} style="boxes" size={[2000, 368]} />)
    const drawn = boxes(container)
    // The strip only the head has (y 368 to 372) is gone from the base; the bottom region keeps the part the base has.
    expect(drawn).toHaveLength(2)
    expect(drawn[0]).toBe(`left: 0%; top: ${(320 / 368) * 100}%; width: 100%; height: ${(48 / 368) * 100}%;`)
    expect(drawn[1]).toBe(`left: 24.8%; top: ${(224 / 368) * 100}%; width: ${(176 / 2000) * 100}%; height: ${(32 / 368) * 100}%;`)
  })

  it('uses the canvas without a size: the diff image and the slider', () => {
    const { container } = render(<Regions page={page} style="outline" />)
    expect(container.querySelectorAll('.regions-outline .region')).toHaveLength(3)
  })

  it('dims around the regions on each side', () => {
    const { container } = render(<Regions page={page} style="dim" size={[2000, 368]} />)
    expect(container.querySelector('svg.regions-dim')?.getAttribute('viewBox')).toBe('0 0 2000 368')
    expect(container.querySelectorAll('.dim-edge')).toHaveLength(2)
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
