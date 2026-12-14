import type { ApprovedElsewhere, ReviewState, SnapshotReview, SnapshotRow, SnapshotState } from '../api/types'
import { usePersistentState } from './theme'

type ReviewBuild = { review_state: ReviewState }
type ReviewSnapshot = { state: SnapshotState; review: SnapshotReview }

/** A new snapshot in a build nobody had to review (a suite's first build, with nothing to compare against): it became the
 * baseline by itself, so it offers no approve or reject (sc-11290). */
export const becameBaseline = (b: ReviewBuild, s: ReviewSnapshot) =>
  b.review_state === 'auto_approved' && s.state === 'added' && s.review == null

/** A suite's first build, with nothing to compare against: everything it sent is new and became the baseline by itself. */
export const baselineBuild = (b: ReviewBuild & { stats: { changed: number; removed: number; failed: number; added: number } }) =>
  b.review_state === 'auto_approved' && b.stats.changed === 0 && b.stats.removed === 0 && b.stats.failed === 0 && b.stats.added > 0

export const reviewable = (b: ReviewBuild, s: ReviewSnapshot) =>
  (s.state === 'changed' || s.state === 'added' || s.state === 'removed') && !becameBaseline(b, s)

/** Whether a changed page offers its page actions ("Also accept this version", and on the hosted app "Always ignore
 * changes in these areas"): a CI build's on the hosted app, and every build `visualci review` serves, whose builds are
 * all `local` and which writes the variant beside the reference. Never a hosted build sent from a laptop, or the
 * read-only `visualci report`. */
export const pageActionable = (
  p: { op: string; state: string },
  mode: string | undefined,
  where: 'hosted' | 'review' | 'report',
) => p.op === 'changed' && p.state === 'changed' && (where === 'review' || (where === 'hosted' && mode === 'ci'))

/** How the build lists its snapshots within a state: the largest change first (as the server sends them), or by name.
 * Shared with the snapshot page, so j and k move in the same order. */
export const REVIEW_ORDERS = ['change', 'name'] as const
export type ReviewOrder = (typeof REVIEW_ORDERS)[number]
export const useReviewOrder = () => usePersistentState<ReviewOrder>('vci-review-order', 'change', REVIEW_ORDERS)

export function compareForReview(order: ReviewOrder) {
  return (a: SnapshotRow, b: SnapshotRow) => {
    const byName = a.name.localeCompare(b.name) || a.platform.localeCompare(b.platform)
    if (order === 'name') return byName
    const fa = a.change?.fraction ?? 0
    const fb = b.change?.fraction ?? 0
    return fb - fa || (b.change?.amount ?? 0) - (a.change?.amount ?? 0) || byName
  }
}

/** "Approved in PR #123" (or "on branch-name"), and by whom: the same new version was approved there already. */
export function approvedElsewhereLabel(e: ApprovedElsewhere) {
  const where = e.pr_number != null ? `in PR #${e.pr_number}` : `on ${e.branch}`
  return `Approved ${where}${e.approved_by ? ` by ${e.approved_by}` : ''}`
}

/** "local-mac" → "Mac", "local-linux" → "Linux", "ci" → "CI". */
export const environmentLabel = (env: string) =>
  env === 'ci' ? 'CI' : env === 'local-mac' ? 'Mac' : env === 'local-linux' ? 'Linux' : env

