import type { ReactNode } from 'react'
import { Link } from '@tanstack/react-router'
import { ApiError } from '../api/client'
import { ErrorBox, Skeleton } from './ui'

/** Loading and error states for a page-level query. 404 reads as "not found", not as a failure. While it loads, the
 * page's own `skeleton` (PageSkeletons.tsx) where it has one. */
export function QueryState({ error, isPending, skeleton }: { error: unknown; isPending: boolean; skeleton?: ReactNode }) {
  if (isPending && skeleton) return skeleton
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
