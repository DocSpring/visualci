import { siteUrl } from '../lib/hosts'
import { GalleryImage } from './GalleryImage'
import './gallery-grid.css'

/** The screens the homepage's gallery figure shows: VisualCI's own published app screenshots. */
const SCREENS = [
  ['app/build/changes', 'A build with changes to review'],
  ['app/snapshot/image', 'A changed screenshot, side by side'],
  ['app/project/builds', "A project's builds"],
  ['app/snapshot/pdf', 'A changed PDF page'],
] as const

/** A small grid of real screenshots from VisualCI's public gallery, light or dark with the page, linking to the gallery:
 * the homepage's picture of what a published gallery holds. Each tile is its own screenshot, so the figure changes
 * only where a screen does. */
export function GalleryGrid() {
  return (
    <a className="lp-grid" href={siteUrl('/screenshots/')} aria-label="VisualCI's screenshots: its own published gallery">
      {SCREENS.map(([screen, alt]) => (
        <span key={screen} className="lp-grid-tile">
          {(['light', 'dark'] as const).map((theme) => (
            <GalleryImage
              key={theme}
              className={`lp-shot-${theme}`}
              name={`screenshots/${screen}/1440-${theme}`}
              width={1440}
              height={900}
              sizes="(max-width: 1200px) calc(50vw - 24px), 254px"
              alt={theme === 'light' ? alt : ''}
            />
          ))}
        </span>
      ))}
    </a>
  )
}
