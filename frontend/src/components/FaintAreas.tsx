import type { DiffResult, PageRow, Region } from '../api/types'
import { plural } from '../lib/format'
import { placed, regionsOn } from './Regions'
import { Hint } from './Tooltip'

type Size = [number, number]

/**
 * The solid areas a page's diff found changed faintly (sc-11840): every pixel under the threshold, but the whole block
 * a little different, so it counts. Outlined with a dashed line and labelled "faint", around the boxes of the pixels
 * that changed. `size` is the image's size, the diff's canvas by default.
 */
export function FaintAreas({ page, size }: { page: PageRow; size?: Size }) {
  const d = page.diff
  if (!d?.faint?.length || !d.width || !d.height) return null
  const [width, height]: Size = size && size[0] > 0 && size[1] > 0 ? size : [d.width, d.height]
  return (
    <span className="faint-areas" aria-hidden>
      {regionsOn(d.faint, [width, height]).map((a, i) => (
        <span key={i} className="faint-area" style={placed(a, [width, height])}>
          <span className="faint-area-label">faint</span>
        </span>
      ))}
    </span>
  )
}

/** Whether a changed region lies inside one of the diff's faint areas: one of its boxes, drawn as the area's outline. */
export function isFaint(r: Region, diff: DiffResult): boolean {
  return (diff.faint ?? []).some(
    (a) => r.x >= a.x && r.y >= a.y && r.x + r.width <= a.x + a.width && r.y + r.height <= a.y + a.height,
  )
}

/**
 * The page's region count, with its faint areas counted once: "2 regions", "a faint change across 960 × 112 px",
 * "2 faint areas", or "3 regions, 2 of them faint".
 */
export function RegionCount({ diff }: { diff: DiffResult }) {
  const total = diff.regions.length
  const faint = diff.regions.filter((r) => isFaint(r, diff)).length
  const areas = diff.faint?.length ?? 0
  if (!total && !areas) return null
  if (!areas) return <span>{plural(total, 'region')}</span>
  const [one] = diff.faint!
  const text = faint < total ? `${plural(total, 'region')}, ${faint} of them faint` : areas > 1 ? `${areas} faint areas` : `a faint change across ${one.width} × ${one.height} px`
  return (
    <Hint content="Dashed: an area that changed a little everywhere, each pixel under the threshold.">
      {text}
    </Hint>
  )
}
