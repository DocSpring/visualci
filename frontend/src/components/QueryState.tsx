import { Link } from '@tanstack/react-router'
import { ApiError } from '../api/client'
import { ErrorBox, Skeleton } from './ui'

/** Loading and error states for a page-level query. 404 reads as "not found", not as a failure. */
export function QueryState({ error, isPending }: { error: unknown; isPending: boolean }) {
  if (isPending) {
    return (
      <div className="page">
        <Skeleton lines={1} height={30} />
        <div style={{ height: 24 }} />
        <Skeleton lines={6} height={44} />
      </div>
    )
  }
  if (error instanceof ApiError && error.status === 404) {
    return (
      <div className="page page-narrow">
        <div className="empty">
          <h3>Not found</h3>
          <p className="muted">It doesn’t exist, or your account isn’t a member of its organization.</p>
          <Link to="/" className="btn btn-secondary">
            Your organizations
          </Link>
        </div>
      </div>
    )
  }
  return (
    <div className="page page-narrow">
      <ErrorBox error={error} />
    </div>
  )
}
