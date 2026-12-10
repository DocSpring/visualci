import { NotePencilIcon, XIcon } from '@phosphor-icons/react'
import { useState } from 'react'
import { Button } from './ui'
import { Tooltip } from './Tooltip'
import { LOCAL } from '../lib/local'

/** A review's optional note: why, shown wherever the review appears (sc-8799). */
export function useReviewNote() {
  const [open, setOpen] = useState(false)
  const [text, setText] = useState('')
  return {
    open,
    text,
    setText,
    show: () => setOpen(true),
    /** What to send: the trimmed text, or nothing. */
    value: text.trim() || undefined,
    /** After a review is made: empty and hidden again. */
    clear: () => {
      setText('')
      setOpen(false)
    },
  }
}

/** "Add note": opens the field ([`ReviewNoteField`]) on a row of its own. It stays where it is while the field is open
 * (pressed, and a click goes to the field), so the review buttons beside it never move (sc-11140). */
export function ReviewNoteButton({ note }: { note: ReturnType<typeof useReviewNote> }) {
  // A local review has no one else to read a note: git's commit message is where the why goes.
  if (LOCAL) return null
  return (
    // On a phone, the pencil alone: the label would push the review buttons onto another row.
    <Tooltip content="Say why you approve or reject. The note is saved with your review, for everyone to read on the build.">
      <Button
        variant="ghost"
        size="sm"
        onClick={() => (note.open ? document.getElementById('review-note')?.focus() : note.show())}
        aria-label="Add note"
        aria-expanded={note.open}
        aria-controls={note.open ? 'review-note' : undefined}
      >
        <NotePencilIcon size={14} aria-hidden /> <span className="hide-sm">Add note</span>
      </Button>
    </Tooltip>
  )
}

/** The note's field, on a row of its own under the review controls so nothing above it moves. It stays open, with
 * what's typed, until a review is sent or its × removes it (which also drops what was typed, so a hidden note is never
 * sent). */
export function ReviewNoteField({ note }: { note: ReturnType<typeof useReviewNote> }) {
  if (!note.open) return null
  return (
    <div className="review-why">
      <span className="review-why-field">
        <label className="sr-only" htmlFor="review-note">
          Why (optional)
        </label>
        <input
          id="review-note"
          className="input"
          autoFocus
          value={note.text}
          maxLength={2000}
          placeholder="Why? (optional)"
          onChange={(e) => note.setText(e.target.value)}
        />
        <Tooltip content="Remove the note">
          <button type="button" className="icon-btn review-why-close" onClick={note.clear} aria-label="Remove the note">
            <XIcon size={14} />
          </button>
        </Tooltip>
      </span>
    </div>
  )
}
