import { useEffect, type ReactNode } from 'react'
import { Link } from '@tanstack/react-router'
import { ApiError } from '../api/client'
import { ErrorBox, Skeleton } from './ui'

/** Reload once to the current build when this page is from an earlier one (lib/staleBuild.ts). Loaded when needed:
 * few pages find nothing, and the app's script has a budget. */
export function reloadIfStale() {
  void import('../lib/staleBuild').then((m) => m.reloadIfStale()).catch(() => {})
}

/** A page that found nothing: from an earlier build, it reloads once to the current one. */
export function useReloadIfStale() {
  useEffect(reloadIfStale, [])
}

/** 404 reads as "not found", where an earlier build reloads to the current one. */
function NotFoundHere() {
  useReloadIfStale()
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
  if (error instanceof ApiError && error.status === 404) return <NotFoundHere />
  return (
    <div className="page page-narrow">
      <ErrorBox error={error} />
    </div>
  )
}
