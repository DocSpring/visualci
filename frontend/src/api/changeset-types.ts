// A pull request's changeset page: what it changes, per suite, against its fork point.

/** One snapshot a pull request adds, changes or removes against its fork point. */
export type ChangesetEntry = {
  name: string
  platform: string
  change: 'added' | 'changed' | 'removed'
  review: 'approved' | 'pending' | 'rejected' | 'failed'
}

export type ChangesetSuite = {
  name: string
  base_build: number | null
  first_build: number
  head_build: number
  finished: boolean
  builds: number
  counts: { added: number; changed: number; removed: number }
  pending: number
  entries: ChangesetEntry[]
}

export type Changeset = { suites: ChangesetSuite[] }
