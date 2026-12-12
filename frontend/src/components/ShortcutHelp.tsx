import type { ReactNode } from 'react'
import { XIcon } from '@phosphor-icons/react'
import { Kbd } from './ui'

/** The snapshot page's keyboard shortcuts (`?`), for a text snapshot or an image one, with the review keys when the
 * person can review. */
/** `comparing`: whether the views of a change and the highlight are shown (not for a snapshot whose pages are all
 *  unchanged), so their keys are listed only when they do something. */
export function ShortcutHelp({ onClose, canReview, isText, comparing }: { onClose: () => void; canReview: boolean; isText: boolean; comparing: boolean }) {
  const rows: { keys: ReactNode; label: string }[] = isText
    ? [
        { keys: <><Kbd>j</Kbd> <Kbd>k</Kbd></>, label: 'Next and previous change' },
        { keys: <><Kbd>[</Kbd> <Kbd>]</Kbd></>, label: 'Previous and next snapshot' },
      ]
    : [
        { keys: <><Kbd>j</Kbd> <Kbd>k</Kbd></>, label: 'Next and previous page' },
        ...(comparing
          ? [
              { keys: <><Kbd>1</Kbd> to <Kbd>6</Kbd></>, label: 'Side by side, diff, slider, baseline, this build, onion skin' },
              { keys: <Kbd>h</Kbd>, label: 'Turn the highlight of changed regions off or on' },
            ]
          : []),
        { keys: <Kbd>z</Kbd>, label: 'Zoom: fit, 100%, 200% (or click an image)' },
        { keys: <><Kbd>[</Kbd> <Kbd>]</Kbd></>, label: 'Previous and next snapshot' },
      ]
  if (canReview) {
    rows.push({ keys: <Kbd>a</Kbd>, label: 'Approve, then open the next snapshot to review' })
    rows.push({ keys: <Kbd>r</Kbd>, label: 'Reject' })
  }
  return (
    <div className="shortcut-help" role="dialog" aria-label="Keyboard shortcuts">
      <div className="shortcut-head">
        <strong>Keyboard shortcuts</strong>
        <button type="button" className="icon-btn" onClick={onClose} aria-label="Close">
          <XIcon size={14} />
        </button>
      </div>
      <dl>
        {rows.map(({ keys, label }) => (
          <div key={label}>
            <dt>{keys}</dt>
            <dd>{label}</dd>
          </div>
        ))}
      </dl>
    </div>
  )
}
