import type { DiffResult, PageRow, Region } from '../api/types'
import { plural } from '../lib/format'
import { placed, regionsOn } from './Regions'
import { Tooltip } from './Tooltip'

type Size = [number, number]

/**
 * The solid areas a page's diff found changed faintly (sc-11840): every pixel under the threshold, but the whole block
 * a little different, so it counts. Outlined with a dashed line around the boxes of the pixels that changed, with
 * nothing over the image: hovering the area says what the outline is. `size` is the image's size, the diff's canvas by default.
 */
export function FaintAreas({ page, size }: { page: PageRow; size?: Size }) {
  const d = page.diff
  if (!d?.faint?.length || !d.width || !d.height) return null
  const [width, height]: Size = size && size[0] > 0 && size[1] > 0 ? size : [d.width, d.height]
  return (
    <span className="faint-areas" aria-hidden>
      {regionsOn(d.faint, [width, height]).map((a, i) => (
        <Tooltip key={i} content="Changed slightly across the whole area, each pixel under your threshold.">
          <span className="faint-area" style={placed(a, [width, height])} />
        </Tooltip>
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

/** The page's region count, "2 regions", with each faint area one region however many boxes its pixels made. */
export function RegionCount({ diff }: { diff: DiffResult }) {
  const count = diff.regions.filter((r) => !isFaint(r, diff)).length + (diff.faint?.length ?? 0)
  return count ? <span>{plural(count, 'region')}</span> : null
}
