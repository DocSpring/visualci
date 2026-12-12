import { useQuery } from '@tanstack/react-query'
import { get } from './client'
import { IMAGE_URL_TTL, buildPath } from './hooks'
import type { ReviewState, SnapshotReview, SnapshotState } from './types'

/** Who decided a step of a snapshot's history: a review in its build, or how an approval reached it without one. */
export type HistoryDecided =
  | { kind: 'review'; action: 'approve' | 'reject'; by: string | null }
  /** An earlier build of the branch approved the same change */
  | { kind: 'carried' }
  /** The base branch's build approved it */
  | { kind: 'inherited'; build: number | null }
  /** The default branch's first build, approved without review */
  | { kind: 'automatic' }
  /** Still the change a review rejected in an earlier build of the branch */
  | { kind: 'rejection_carried'; build: number | null }

/** A build that added, changed or removed the snapshot, and its image then. */
export type HistoryStep = {
  build: number
  /** The snapshot in that build, for its page */
  snapshot: string
  branch: string
  pr_number: number | null
  commit: string
  created_at: string
  state: SnapshotState
  review: SnapshotReview
  /** The build's review: what became of a step nobody decided */
  build_review: ReviewState
  decided: HistoryDecided | null
  image: { url: string; color: string | null; width: number | null; height: number | null } | null
}

export type SnapshotHistory = {
  build_number: number
  snapshot: { id: string; name: string; platform: string; kind: string }
  /** Newest first */
  steps: HistoryStep[]
  /** Older steps than these exist */
  more: boolean
}

export function useSnapshotHistory(org: string, project: string, n: number, id: string) {
  return useQuery({
    queryKey: ['snapshot-history', org, project, n, id],
    queryFn: () => get<SnapshotHistory>(`${buildPath(org, project, n)}/snapshots/${encodeURIComponent(id)}/history`),
    staleTime: 5 * 60_000,
    // The images' links expire
    refetchInterval: IMAGE_URL_TTL,
  })
}
