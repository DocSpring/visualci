// Hints on a build's snapshot rows that come from other builds (`SnapshotRow` in types.ts).

/** The same new version was already approved in another build: on another branch, or earlier on this one. */
export type ApprovedElsewhere = {
  branch: string
  pr_number: number | null
  build: number
  snapshot_id: string
  approved_by: string | null
  approved_at: string
}

/** A merge queue build's change that settled without a review: every changed region is one its pull requests (`prs`)
 * approved, with the same pixels before and after, and none of them overlap. "Settled: made of PR #5's and PR #6's
 * approved changes". */
export type Composed = { prs: number[]; label: string }
