import { useId } from 'react'
import type { PageRow, Region } from '../api/types'
import { MaskedAreas } from './MaskedAreas'
import { FaintAreas, isFaint } from './FaintAreas'
import { MovedBlocks } from './MovedBlocks'

/** How changed regions are marked on a page's images: filled boxes, rings around them, everything else dimmed, or
 *  nothing. */
export const HIGHLIGHTS = ['boxes', 'outline', 'dim', 'off'] as const
export type Highlight = (typeof HIGHLIGHTS)[number]

type Size = [number, number]

/**
 * The parts of the regions (in the diff's canvas pixels) that fall on an image of `size`, which sits top-left on the
 * canvas. When a page's size changed, the canvas is as large as the larger side, so a region in the strip only the
 * larger side has is cut to the smaller image, or left out where the smaller image has none of it.
 */
export function regionsOn(regions: Region[], [width, height]: Size): Region[] {
  return regions.flatMap((r) => {
    const x = Math.max(0, r.x)
    const y = Math.max(0, r.y)
    const right = Math.min(width, r.x + r.width)
    const bottom = Math.min(height, r.y + r.height)
    return right > x && bottom > y ? [{ x, y, width: right - x, height: bottom - y }] : []
  })
}

/**
 * What's drawn over a page's image: the hatched masked areas, and the changed regions in the chosen style. `size` is
 * that image's size: a base or head image whose size differs from the other side's; the diff and the slider are as
 * large as the canvas, the default. `side` "base" for the baseline's image, where moved blocks were.
 */
export function Overlays({ page, style, size, side }: { page: PageRow; style: Highlight; size?: Size; side?: 'base' }) {
  if (style === 'off') return null
  return (
    <>
      <MaskedAreas diff={page.diff} />
      <MovedBlocks page={page} size={size} side={side} />
      <FaintAreas page={page} size={size} />
      <Regions page={page} style={style} size={size} />
    </>
  )
}

/**
 * The boxes a page's diff shows. A page whose width changed (Letter to A4) was laid out again: none, since comparing
 * it pixel for pixel marks nothing a reader can use. One that only grew or shrank in height boxes what changed in the
 * rows both images have, and the strip only one has gets a box of its own, unless a mask covers it (diffs before 9 Dec
 * 2026 merged them).
 */
function shownRegions(page: PageRow): Region[] {
  const d = page.diff!
  if (!d.size_changed) return d.regions
  const [base, head] = [page.base_size, page.head_size]
  if (!base || !head) return d.regions
  if (base[0] !== head[0]) return []
  const shared = Math.min(base[1], head[1])
  const inside = regionsOn(d.regions, [d.width, shared])
  // The strip has a box when the diff boxed it (merged with another before 9 Dec 2026): none when a mask covers it.
  if (!d.regions.some((r) => r.y + r.height > shared)) return inside
  return [{ x: 0, y: shared, width: d.width, height: Math.max(base[1], head[1]) - shared }, ...inside]
}

/** A box in an image's pixels, placed over that image as percentages of its `size`. */
export function placed(r: Region, [width, height]: Size) {
  return {
    left: `${(r.x / width) * 100}%`,
    top: `${(r.y / height) * 100}%`,
    width: `${(r.width / width) * 100}%`,
    height: `${(r.height / height) * 100}%`,
  }
}

export function Regions({ page, style, size }: { page: PageRow; style: Highlight; size?: Size }) {
  const maskId = `dim${useId().replace(/[^A-Za-z0-9_-]/g, '')}`
  const d = page.diff
  if (style === 'off' || !d || !d.width || !d.height) return null
  const [width, height]: Size = size && size[0] > 0 && size[1] > 0 ? size : [d.width, d.height]
  // A faint area's boxes are left to its dashed outline: a fill would cover the faint change it marks
  const regions = regionsOn(shownRegions(page).filter((r) => !isFaint(r, d)), [width, height])
  if (!regions.length) return null
  if (style === 'dim') {
    // A veil over the whole image with a hole for each region, a little larger than the region so its edges show.
    const pad = Math.max(4, Math.round(Math.max(width, height) * 0.004))
    const holes = regions.map((r) => ({
      x: r.x - pad,
      y: r.y - pad,
      width: r.width + 2 * pad,
      height: r.height + 2 * pad,
    }))
    return (
      <svg className="regions regions-dim" viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="none" aria-hidden>
        <mask id={maskId}>
          <rect width={width} height={height} fill="white" />
          {holes.map((h, i) => (
            <rect key={i} {...h} fill="black" />
          ))}
        </mask>
        <rect className="dim-veil" width={width} height={height} mask={`url(#${maskId})`} />
        {holes.map((h, i) => (
          <rect key={i} className="dim-edge" {...h} vectorEffect="non-scaling-stroke" />
        ))}
      </svg>
    )
  }
  return (
    <span className={`regions regions-${style}`} aria-hidden>
      {regions.map((r, i) => (
        <span
          key={i}
          className="region"
          style={placed(r, [width, height])}
        />
      ))}
    </span>
  )
}
