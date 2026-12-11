import type { DiffResult, Moved, PageRow } from '../api/types'
import { plural } from '../lib/format'
import { placed } from './Regions'
import { Hint } from './Tooltip'

type Size = [number, number]

/** "↓ 20 px", "↑ 8 px" or, moved by a fraction of a pixel, "↑ 23.4 px": how far a block moved, all its label says (the
 * legend says what a moved block is). */
function movedLabel(m: Moved): string {
  const px = Math.abs(m.dy + (m.fraction ?? 0) / 8)
  return `${m.dy > 0 ? '↓' : '↑'} ${m.fraction ? px.toFixed(1) : px} px`
}

/**
 * The blocks a page's diff found moved (sc-9079), outlined in green with how far each moved: they match where they
 * came from, so they're neither boxed nor counted. In this build's pixels; on the baseline's image (`side` "base") each
 * is drawn where it was. `size` is the image's size, the diff's canvas by default.
 */
export function MovedBlocks({ page, size, side }: { page: PageRow; size?: Size; side?: 'base' }) {
  const d = page.diff
  const moved = d?.moved ?? []
  if (!d || !moved.length || !d.width || !d.height) return null
  const [width, height]: Size = size && size[0] > 0 && size[1] > 0 ? size : [d.width, d.height]
  return (
    <span className="moved-blocks" aria-hidden>
      {moved.map((m, i) => {
        const y = side === 'base' ? m.y - m.dy : m.y
        const bottom = Math.min(height, y + m.height)
        if (bottom <= y || y < 0) return null
        return (
          <span
            key={i}
            className={y === 0 ? 'moved-block moved-block-at-top' : 'moved-block'}
            style={placed({ x: m.x, y, width: Math.min(m.width, width - m.x), height: bottom - y }, [width, height])}
          >
            <span className="moved-block-label">{movedLabel(m)}</span>
          </span>
        )
      })}
    </span>
  )
}

/** The page's legend for its moved blocks: how many, and on hover, focus or a tap, what one is. */
export function MovedHint({ diff }: { diff: DiffResult }) {
  const count = diff.moved?.length ?? 0
  if (!count) return null
  return (
    <Hint content="Green outline: a block that moved and matches where it came from. It isn't counted; anything in it that also changed is boxed.">
      {plural(count, 'moved block')}
    </Hint>
  )
}
