// Kept out of lib/review.ts, which every page loads through components/ui.tsx: only the build page groups its list,
// and the landing page's script has a budget (scripts/js-budget.mjs).
import type { ChangeGroup, SnapshotRow } from '../api/types'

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
