import { useId, useState } from 'react'
import { useHeardAbout } from '../api/hooks'
import type { HeardAboutOption } from '../api/types'
import { Button } from './ui'

/** "How did you hear about VisualCI?", asked once after sign-up. Optional: Skip closes it for good. */
export function HeardAboutCard({ options }: { options: HeardAboutOption[] }) {
  const id = useId()
  const answer = useHeardAbout()
  const [source, setSource] = useState('')
  const [detail, setDetail] = useState('')
  const chosen = options.find((o) => o.key === source)
  return (
    <form
      className="panel heard-about"
      aria-labelledby={`${id}-title`}
      onSubmit={(e) => {
        e.preventDefault()
        if (source) answer.mutate({ source, detail: detail.trim() || undefined })
      }}
    >
      <h2 id={`${id}-title`}>How did you hear about VisualCI?</h2>
      <div className="heard-about-options" role="radiogroup" aria-labelledby={`${id}-title`}>
        {options.map((o) => (
          <label key={o.key} className="heard-about-option">
            <input type="radio" name={`${id}-source`} value={o.key} checked={source === o.key} onChange={() => setSource(o.key)} />
            {o.label}
          </label>
        ))}
      </div>
      {chosen?.detail_label && (
        <input
          className="input"
          aria-label={chosen.detail_label}
          placeholder={chosen.detail_label}
          maxLength={255}
          value={detail}
          onChange={(e) => setDetail(e.target.value)}
        />
      )}
      <div className="heard-about-actions">
        <Button variant="ghost" size="sm" disabled={answer.isPending} onClick={() => answer.mutate({ skip: true })}>
          Skip
        </Button>
        <Button type="submit" variant="primary" size="sm" loading={answer.isPending} disabled={!source}>
          Save
        </Button>
      </div>
    </form>
  )
}
