import type { DiffResult, PageRow } from '../api/types'
import { MovedHint } from './MovedBlocks'
import { placed, regionsOn } from './Regions'
import { Hint } from './Tooltip'

type Size = [number, number]

/**
 * What a page's faint areas come to in words, as the build's summary says it: "a faint change across 960 × 112 px",
 * or "faint changes across 2 areas".
 */
export function describeFaint(diff: DiffResult): string | null {
  const faint = diff.faint ?? []
  if (faint.length === 0) return null
  if (faint.length > 1) return `faint changes across ${faint.length} areas`
  return `a faint change across ${faint[0].width} × ${faint[0].height} px`
}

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
        <span key={i} className={a.y === 0 ? 'faint-area faint-area-at-top' : 'faint-area'} style={placed(a, [width, height])}>
          <span className="faint-area-label">faint</span>
        </span>
      ))}
    </span>
  )
}

/** The page's legend for the areas its diff marks beside the boxes: moved blocks, and faint changes with what they are. */
export function AreaHints({ diff }: { diff: DiffResult }) {
  const faint = describeFaint(diff)
  return (
    <>
      <MovedHint diff={diff} />
      {faint && (
        <Hint content="Dashed outline: a solid area whose colour changed a little everywhere. Each pixel is under the threshold, but together they count.">
          {faint}
        </Hint>
      )}
    </>
  )
}
