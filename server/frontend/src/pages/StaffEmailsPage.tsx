import { useState } from 'react'
import { Link } from '@tanstack/react-router'
import { useStaffEmails } from '../api/hooks'
import { QueryState } from '../components/QueryState'
import { Pill } from '../components/ui'

/** Staff only: every customer email rendered with sample data, for reviewing the copy and the layout. */
export function StaffEmailsPage() {
  const q = useStaffEmails()
  const [view, setView] = useState<'html' | 'text'>('html')
  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  return (
    <div className="page">
      <div className="page-head">
        <h1>Emails</h1>
        <span className="row-actions">
          <div className="seg seg-sm" role="radiogroup" aria-label="Show">
            {(['html', 'text'] as const).map((v) => (
              <button
                key={v}
                type="button"
                role="radio"
                aria-checked={view === v}
                className="seg-btn"
                onClick={() => setView(v)}
              >
                {v === 'html' ? 'HTML' : 'Text'}
              </button>
            ))}
          </div>
          <Link to="/staff" className="btn btn-secondary btn-sm">
            Sign-ups
          </Link>
        </span>
      </div>
      <div className="email-previews">
        {q.data.emails.map((e) => (
          <section key={e.label} className="email-preview">
            <div className="email-preview-head">
              <strong>{e.label}</strong> <code className="mono">{e.kind}</code>{' '}
              {e.can_turn_off && <Pill>can be turned off</Pill>}
              <div className="muted">Subject: {e.subject}</div>
            </div>
            {view === 'html' ? (
              <iframe className="email-frame" title={e.label} srcDoc={e.html} sandbox="" />
            ) : (
              <pre className="email-text">{e.text}</pre>
            )}
          </section>
        ))}
      </div>
    </div>
  )
}
