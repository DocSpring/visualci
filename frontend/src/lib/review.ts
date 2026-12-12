import type { ApprovedElsewhere, ChangeGroup, ReviewState, SnapshotReview, SnapshotRow, SnapshotState } from '../api/types'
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

/** A list's entries with each change group's members together, at its first member's place: one snapshot, or a group
 * of two or more that changed in exactly the same way (sc-12357). A group with one member in this list shows as that
 * snapshot. */
export type ListEntry = { snapshot: SnapshotRow } | { group: ChangeGroup; members: SnapshotRow[] }

export function withChangeGroups(list: SnapshotRow[], groups: ChangeGroup[] | undefined): ListEntry[] {
  const byId = new Map((groups ?? []).map((g) => [g.id, g]))
  const members = new Map<string, SnapshotRow[]>()
  for (const s of list) {
    if (s.change_group && byId.has(s.change_group)) members.set(s.change_group, [...(members.get(s.change_group) ?? []), s])
  }
  const out: ListEntry[] = []
  for (const s of list) {
    const shared = s.change_group ? members.get(s.change_group) : undefined
    if (!shared || shared.length < 2) out.push({ snapshot: s })
    else if (shared[0] === s) out.push({ group: byId.get(s.change_group!)!, members: shared })
  }
  return out
}
