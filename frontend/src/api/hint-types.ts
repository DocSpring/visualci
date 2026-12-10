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

/** A merge queue build's change that settled without a review: every changed region (a text snapshot's hunk) is one
 * its pull requests (`prs`) approved, with the same content before and after, and none of them overlap. "Settled: made of PR #5's and PR #6's
 * approved changes". */
export type Composed = { prs: number[]; label: string }

/** A rejected build's `rejected`: how to clear it (`short` for the page, `full` for its tooltip), whether every rejected
 * change was rejected as flaky, and the build a rejection this build only carries came from (sc-10003). */
export type Rejected = { short: string; full: string; flaky: boolean; from_build: number | null }

/** A line of text that moved between pages. */
export type MovedLine = { text: string; from_page: number; to_page: number }
