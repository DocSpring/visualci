import type { DiffResult } from '../api/types'
import { Hint } from './Tooltip'

/**
 * The areas an ignore rule's `region`, `rects` or `pdf_text_patterns` left out of the diff, hatched over a page's image
 * (in the diff's canvas pixels, as percentages, so they follow the image at any zoom). Changes inside them weren't
 * compared. An area a pattern made is a "Masked text" button whose hint names the pattern, on hover, focus or a tap.
 */
export function MaskedAreas({ diff }: { diff: DiffResult | null }) {
  const areas = diff?.masked ?? []
  if (!diff || !areas.length || !diff.width || !diff.height) return null
  const labels = diff.masked_labels ?? []
  return (
    <span className="masked-areas" aria-hidden={labels.some(Boolean) ? undefined : true}>
      {areas.map((r, i) => (
        <span
          key={i}
          className="masked-area"
          aria-hidden={labels[i] ? undefined : true}
          // A tap on the hint opens it and nothing else: the image under it zooms on a click.
          onClick={labels[i] ? (e) => e.stopPropagation() : undefined}
          style={{
            left: `${(r.x / diff.width) * 100}%`,
            top: `${(r.y / diff.height) * 100}%`,
            width: `${(r.width / diff.width) * 100}%`,
            height: `${(r.height / diff.height) * 100}%`,
          }}
        >
          {labels[i] && (
            <Hint
              content={
                <>
                  Masked text: <code>{labels[i]}</code>
                </>
              }
              label="Masked text"
              className="masked-area-hint"
            >
              {null}
            </Hint>
          )}
        </span>
      ))}
    </span>
  )
}
