import { HIGHLIGHTS, type Highlight } from './Regions'
import { NEW, OLD } from './PageImages'
import { OpacityPick } from './Onion'
import { Select } from './Select'
import { Tooltip } from './Tooltip'
import { Kbd } from './ui'
import { SNAPSHOT_MODES, type SnapshotMode as Mode } from '../lib/snapshotModes'

const modeLabel: Record<Mode, string> = {
  side: 'Side by side',
  diff: 'Diff',
  slider: 'Slider',
  base: OLD,
  head: NEW,
  onion: 'Onion skin',
}
const modeHint: Record<Mode, string> = {
  side: 'The baseline and this build next to each other, with the changes marked on both.',
  diff: 'One image with the changed pixels marked in colour.',
  slider: 'This build over the baseline: drag the divider to wipe between them.',
  base: 'The approved baseline on its own.',
  head: "This build's image on its own.",
  onion: 'This build over the baseline, see-through: set how much of it shows with Opacity.',
}

const highlightLabel: Record<Highlight, string> = { boxes: 'Boxes', outline: 'Outline', dim: 'Dim the rest', off: 'Off' }
const HIGHLIGHT_OPTIONS = HIGHLIGHTS.map((h) => ({ value: h, label: highlightLabel[h] }))

/** The snapshot page's views of a change, keys 1 to 6. */
export function ViewModes({ mode, setMode }: { mode: Mode; setMode: (m: Mode) => void }) {
  return (
    <div className="seg view-modes" role="radiogroup" aria-label="View mode">
      {SNAPSHOT_MODES.map((m, i) => (
        <Tooltip key={m} content={modeHint[m]} side="bottom">
          <button type="button" role="radio" aria-checked={mode === m} className="seg-btn" onClick={() => setMode(m)}>
            {modeLabel[m]}
            <Kbd>{i + 1}</Kbd>
          </button>
        </Tooltip>
      ))}
    </div>
  )
}

/** How the changes are marked, or in the onion skin, which marks nothing, how see-through this build is. */
export function ViewPick({ mode, highlight, setHighlight }: { mode: Mode; highlight: Highlight; setHighlight: (h: Highlight) => void }) {
  if (mode === 'onion') return <OpacityPick />
  return (
    <span className="highlight-pick">
      <span aria-hidden>Highlight</span>
      <Tooltip content={<>How the changed regions are marked on the images. <Kbd>h</Kbd> turns the marks off and on.</>}>
        <Select size="sm" className="select-fit" aria-label="Highlight" value={highlight} onValueChange={setHighlight} options={HIGHLIGHT_OPTIONS} />
      </Tooltip>
    </span>
  )
}
