import type { DiffResult } from '../api/types'

/**
 * The areas an ignore rule's `region` or `rects` left out of the diff, hatched over a page's image (in the diff's canvas
 * pixels, as percentages, so they follow the image at any zoom). Changes inside them weren't compared.
 */
export function MaskedAreas({ diff }: { diff: DiffResult | null }) {
  const areas = diff?.masked ?? []
  if (!diff || !areas.length || !diff.width || !diff.height) return null
  return (
    <span className="masked-areas" aria-hidden>
      {areas.map((r, i) => (
        <span
          key={i}
          className="masked-area"
          style={{
            left: `${(r.x / diff.width) * 100}%`,
            top: `${(r.y / diff.height) * 100}%`,
            width: `${(r.width / diff.width) * 100}%`,
            height: `${(r.height / diff.height) * 100}%`,
          }}
        />
      ))}
    </span>
  )
}
