import { Link } from '@tanstack/react-router'
import { useStaffSignups } from '../api/hooks'
import { QueryState } from '../components/QueryState'
import { Empty } from '../components/ui'
import { fullDate, timeAgo } from '../lib/format'
import type { Waitlist } from '../api/types'

/** Staff only: the newest sign-ups and how each heard about VisualCI, then the waitlist. */
export function StaffPage() {
  const q = useStaffSignups()
  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const list = q.data.signups
  return (
    <div className="page">
      <div className="page-head">
        <h1>Sign-ups</h1>
        <span className="row-actions">
          <Link to="/staff/emails" className="btn btn-secondary btn-sm">
            Emails
          </Link>
          <Link to="/staff/feedback" className="btn btn-secondary btn-sm">
            Feedback
          </Link>
        </span>
      </div>
      {list.length === 0 ? (
        <Empty title="No sign-ups yet" />
      ) : (
        <div className="table-wrap">
          <table className="tbl">
            <thead>
              <tr>
                <th>Who</th>
                <th>Heard about us</th>
                <th className="num">When</th>
              </tr>
            </thead>
            <tbody>
              {list.map((u) => (
                <tr key={u.email}>
                  <td>
                    <strong>{u.name}</strong>{' '}
                    <span className="muted">{u.login ? `@${u.login}` : u.email}</span>
                  </td>
                  <td>{u.heard_about ?? <span className="muted">—</span>}</td>
                  <td className="num muted" title={fullDate(u.created_at)}>
                    {timeAgo(u.created_at)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      <WaitlistSection waitlist={q.data.waitlist} />
    </div>
  )
}

/** The waitlist: everyone who signed in while sign-ups were closed, how many have signed up since, the latest 20. */
function WaitlistSection({ waitlist }: { waitlist: Waitlist }) {
  return (
    <section>
      <div className="section-head">
        <h2>Waitlist</h2>
        <span className="stat-counts">
          <span className="stat-count">
            <b>{waitlist.total}</b> on the waitlist
          </span>
          <span className="stat-count" data-tone="added">
            <b>{waitlist.signed_up_since}</b> signed up since
          </span>
        </span>
      </div>
      {waitlist.entries.length === 0 ? (
        <Empty title="Nobody on the waitlist" />
      ) : (
        <div className="table-wrap">
          <table className="tbl">
            <thead>
              <tr>
                <th>Who</th>
                <th>Email</th>
                <th>Source</th>
                <th>Signed up</th>
                <th className="num">Joined</th>
              </tr>
            </thead>
            <tbody>
              {waitlist.entries.map((w) => (
                <tr key={`${w.login}-${w.created_at}`}>
                  <td>
                    {w.name && <strong>{w.name}</strong>} <span className="muted">@{w.login}</span>
                  </td>
                  <td>{w.email ?? <span className="muted">—</span>}</td>
                  <td>{w.source}</td>
                  <td>
                    {w.signed_up_at ? (
                      <span title={fullDate(w.signed_up_at)}>{timeAgo(w.signed_up_at)}</span>
                    ) : (
                      <span className="muted">Waiting</span>
                    )}
                  </td>
                  <td className="num muted" title={fullDate(w.created_at)}>
                    {timeAgo(w.created_at)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  )
}
