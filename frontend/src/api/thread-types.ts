// Comment threads on a snapshot (`/api/ui/.../threads`), re-exported by types.ts.

/** Where a thread is pinned, as fractions of the image. */
export type Anchor = { kind: 'image' } | { kind: 'point'; x: number; y: number } | { kind: 'box'; x: number; y: number; w: number; h: number }

export type ThreadComment = {
  id: string
  author: { kind: 'person' | 'agent'; name: string | null; agent: string | null }
  body: string
  created_at: string
  updated_at: string
}

export type Thread = {
  id: string
  scope?: 'snapshot'
  snapshot: string
  platform: string
  page: number | null
  side: 'base' | 'head'
  anchor: Anchor
  started_in_build: number | null
  /** The snapshot's id in the build the thread was drawn on, to link there. */
  started_in_snapshot: string | null
  resolved: boolean
  resolved_at: string | null
  comments: ThreadComment[]
}

/** A build-level thread (sc-11779): a rejection's comment on a whole build, open on its branch until resolved. */
export type BuildNote = {
  id: string
  scope: 'build'
  started_in_build: number | null
  resolved: boolean
  comments: ThreadComment[]
}
