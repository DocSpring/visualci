import type { Region } from '../api/types'

/** The thumbnail's shape: 4:3, as the other rows' thumbnails. */
const ASPECT = 4 / 3

/**
 * An ignored change's thumbnail: the page it was ignored on, cropped to the areas it ignores (with room around them),
 * each area boxed as the snapshot page boxes changes, so the list says what each one ignores.
 */
export function AreaThumb({ url, size, regions }: { url: string; size: [number, number]; regions: Region[] }) {
  const [w, h] = size
  const x0 = Math.min(...regions.map((r) => r.x))
  const y0 = Math.min(...regions.map((r) => r.y))
  const x1 = Math.max(...regions.map((r) => r.x + r.width))
  const y1 = Math.max(...regions.map((r) => r.y + r.height))
  // The areas with a margin, widened or heightened to the thumbnail's shape, inside the page where it fits.
  const pad = Math.max(16, Math.max(x1 - x0, y1 - y0) * 0.5)
  let vw = Math.min(w, x1 - x0 + 2 * pad)
  let vh = Math.min(h, y1 - y0 + 2 * pad)
  if (vw / vh < ASPECT) vw = Math.min(w, vh * ASPECT)
  else vh = Math.min(h, vw / ASPECT)
  const vx = Math.min(Math.max(0, (x0 + x1 - vw) / 2), w - vw)
  const vy = Math.min(Math.max(0, (y0 + y1 - vh) / 2), h - vh)
  return (
    <svg className="page-exception-thumb area-thumb" viewBox={`${vx} ${vy} ${vw} ${vh}`} aria-hidden>
      <image href={url} width={w} height={h} />
      {regions.map((r, i) => (
        <rect key={i} x={r.x} y={r.y} width={r.width} height={r.height} vectorEffect="non-scaling-stroke" />
      ))}
    </svg>
  )
}
