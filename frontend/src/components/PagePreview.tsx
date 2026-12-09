import { useRef } from 'react'
import { XIcon } from '@phosphor-icons/react'
import type { Region } from '../api/types'

/** The preview's shape: 4:3. */
const ASPECT = 4 / 3

/** The areas with a margin, widened or heightened to the preview's shape, inside the page where it fits. */
function cropTo([w, h]: [number, number], regions: Region[]) {
  const x0 = Math.min(...regions.map((r) => r.x))
  const y0 = Math.min(...regions.map((r) => r.y))
  const x1 = Math.max(...regions.map((r) => r.x + r.width))
  const y1 = Math.max(...regions.map((r) => r.y + r.height))
  const pad = Math.max(16, Math.max(x1 - x0, y1 - y0) * 0.5)
  let vw = Math.min(w, x1 - x0 + 2 * pad)
  let vh = Math.min(h, y1 - y0 + 2 * pad)
  if (vw / vh < ASPECT) vw = Math.min(w, vh * ASPECT)
  else vh = Math.min(h, vw / ASPECT)
  const vx = Math.min(Math.max(0, (x0 + x1 - vw) / 2), w - vw)
  const vy = Math.min(Math.max(0, (y0 + y1 - vh) / 2), h - vh)
  return `${vx} ${vy} ${vw} ${vh}`
}

/** The page with its areas boxed, as the snapshot page boxes changes. */
function Boxed({ url, size, regions, viewBox }: { url: string; size: [number, number]; regions: Region[]; viewBox: string }) {
  return (
    <svg className="boxed-page" viewBox={viewBox} aria-hidden>
      <image href={url} width={size[0]} height={size[1]} />
      {regions.map((r, i) => (
        <rect key={i} x={r.x} y={r.y} width={r.width} height={r.height} vectorEffect="non-scaling-stroke" />
      ))}
    </svg>
  )
}

/**
 * An also accepted version's or ignored change's page, large enough to see what it is: an ignored change cropped to
 * the areas it ignores, each boxed. Clicking it opens the whole page (with the boxes), so someone can decide whether
 * to keep or remove it (Nathan, 9 Dec 2026).
 */
export function PagePreview({ url, label, areas }: {
  url: string
  /** What the page is, for the button and the full view's title: "receipt.pdf, page 2". */
  label: string
  areas?: { size: [number, number]; regions: Region[] }
}) {
  const dialog = useRef<HTMLDialogElement>(null)
  return (
    <>
      <button type="button" className="page-preview" aria-label={`Show ${label}`} onClick={() => dialog.current?.showModal()}>
        {areas ? (
          <Boxed url={url} size={areas.size} regions={areas.regions} viewBox={cropTo(areas.size, areas.regions)} />
        ) : (
          <img src={url} alt="" loading="lazy" />
        )}
      </button>
      <dialog
        ref={dialog}
        className="page-preview-dialog"
        aria-label={label}
        onClick={(e) => e.target === e.currentTarget && dialog.current?.close()}
      >
        <div className="page-preview-head">
          <span className="mono">{label}</span>
          <button type="button" className="icon-btn" aria-label="Close" onClick={() => dialog.current?.close()}>
            <XIcon size={16} />
          </button>
        </div>
        {areas ? (
          <Boxed url={url} size={areas.size} regions={areas.regions} viewBox={`0 0 ${areas.size[0]} ${areas.size[1]}`} />
        ) : (
          <img src={url} alt="" />
        )}
      </dialog>
    </>
  )
}
