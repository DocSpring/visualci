// Where a derived picture (visualci.yml `derived`, a landing page showing the app's screens) draws each of its sources,
// outlined over this build's image, with the source's name on hovering it, so whoever approves a rule's picture sees what
// each part of it stands for without a label covering the picture.
import { createContext, useContext } from 'react'
import type { DerivedRect } from '../api/types'
import { placed, type Highlight } from './Regions'
import { Tooltip } from './Tooltip'

/** The snapshot's rectangles and when they show: `always` on an added picture or one whose rectangles moved, `boxes`
 * on a changed one, with the Boxes highlight. */
export type SourceRectsShown = { rects: DerivedRect[]; when: 'always' | 'boxes' } | null

export const SourceRectsContext = createContext<SourceRectsShown>(null)

/** What a snapshot shows: none unless it's a derived picture with rectangles, added, moved or changed. */
export function sourceRectsOf(snapshot: { state: string; derived_rects?: DerivedRect[] | null }, moved: boolean): SourceRectsShown {
  const rects = snapshot.derived_rects
  if (!rects?.length) return null
  if (snapshot.state === 'added' || moved) return { rects, when: 'always' }
  return snapshot.state === 'changed' ? { rects, when: 'boxes' } : null
}

/** The rectangles over an image of `size` (this build's): drawn in its pixels, as the diff's regions are. */
export function SourceRects({ size, highlight }: { size?: [number, number]; highlight: Highlight }) {
  const shown = useContext(SourceRectsContext)
  if (!shown || !size || !size[0] || !size[1]) return null
  if (shown.when === 'boxes' && highlight !== 'boxes') return null
  return (
    <span className="source-rects">
      {shown.rects.map((r, i) => (
        <Tooltip key={i} content={r.source}>
          <span className="source-rect" style={placed(r, size)} />
        </Tooltip>
      ))}
    </span>
  )
}
