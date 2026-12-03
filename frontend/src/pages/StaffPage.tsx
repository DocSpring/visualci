import { Link } from '@tanstack/react-router'
import { useStaffSignups } from '../api/hooks'
import { QueryState } from '../components/QueryState'
import { Empty } from '../components/ui'
import { fullDate, timeAgo } from '../lib/format'

/** Staff only: the newest sign-ups and how each heard about VisualCI. */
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
    </div>
  )
}
