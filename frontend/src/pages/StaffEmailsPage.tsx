import { useState } from 'react'
import { Link } from '@tanstack/react-router'
import { useResolveEmail, useStaffEmails } from '../api/hooks'
import type { FailedEmail } from '../api/types'
import { errorMessage } from '../api/client'
import { QueryState } from '../components/QueryState'
import { Button, Pill } from '../components/ui'
import { timeAgo } from '../lib/format'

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
      {q.data.failed.length > 0 && <FailedEmails failed={q.data.failed} />}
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

/** Failed emails: /status pages until each one is retried or dismissed. */
function FailedEmails({ failed }: { failed: FailedEmail[] }) {
  const resolve = useResolveEmail()
  return (
    <section className="failed-emails">
      <h2>Failed</h2>
      <ul className="rows">
        {failed.map((e) => (
          <li key={e.id} className="failed-email">
            <span className="failed-email-main">
              <strong>
                <code className="mono">{e.kind}</code> to {e.recipient}
              </strong>
              <span className="muted">
                {e.org ? `${e.org}, ` : ''}
                {e.attempts} attempts, failed {timeAgo(e.failed_at)}
                {e.last_error ? `: ${e.last_error}` : ''}
              </span>
            </span>
            <span className="row-actions">
              <Button size="sm" loading={resolve.isPending && resolve.variables?.id === e.id && resolve.variables.action === 'retry'} onClick={() => resolve.mutate({ id: e.id, action: 'retry' })}>
                Retry
              </Button>
              <Button size="sm" variant="ghost" loading={resolve.isPending && resolve.variables?.id === e.id && resolve.variables.action === 'dismiss'} onClick={() => resolve.mutate({ id: e.id, action: 'dismiss' })}>
                Dismiss
              </Button>
            </span>
          </li>
        ))}
      </ul>
      {resolve.isError && <p className="field-error">{errorMessage(resolve.error)}</p>}
    </section>
  )
}
