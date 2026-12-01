import { useStaffFeedback } from '../api/hooks'
import { QueryState } from '../components/QueryState'
import { Empty, Pill } from '../components/ui'
import type { StaffFeedback } from '../api/types'
import { fullDate, timeAgo } from '../lib/format'

/** Staff only: the feedback agents send about VisualCI, newest first. Each piece is also emailed to support. */
export function StaffFeedbackPage() {
  const q = useStaffFeedback()
  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const items = q.data.feedback
  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>Feedback</h1>
          <p className="muted">What agents sent with support_send or the API, newest first.</p>
        </div>
      </div>
      {items.length === 0 ? <Empty title="No feedback yet" /> : items.map((f) => <Item key={f.id} f={f} />)}
    </div>
  )
}

function Item({ f }: { f: StaffFeedback }) {
  const from = f.user ? `${f.user.name ?? ''} <${f.user.email}>`.trim() : f.project ? `${f.project} (project token)` : 'unknown'
  const details: [string, string | null][] = [
    ['Impact', f.impact],
    ['Task', f.task],
    ['Tool', f.tool],
    ['Error', f.error],
    ['Suggestion', f.suggestion],
    ['Session', f.session],
    ['Request IDs', f.request_ids?.length ? f.request_ids.join(', ') : null],
    ['Agent', f.agent ? JSON.stringify(f.agent) : null],
  ]
  return (
    <section className="panel">
      <div className="section-head">
        <h2>{f.title}</h2>
        <Pill>{f.kind}</Pill>
      </div>
      <p className="muted">
        {from} · {f.channel}
        {f.client ? ` (${f.client})` : ''} · <span title={fullDate(f.created_at)}>{timeAgo(f.created_at)}</span>
        {f.notified_at ? '' : ' · not emailed yet'}
      </p>
      <p style={{ whiteSpace: 'pre-wrap' }}>{f.description}</p>
      <dl>
        {details
          .filter(([, v]) => v)
          .map(([k, v]) => (
            <div key={k}>
              <dt className="muted">{k}</dt>
              <dd className="mono">{v}</dd>
            </div>
          ))}
      </dl>
    </section>
  )
}
