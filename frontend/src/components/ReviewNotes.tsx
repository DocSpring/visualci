import { CheckIcon } from '@phosphor-icons/react'
import { Link } from '@tanstack/react-router'
import { useResolveNote } from '../api/hooks'
import type { BuildNote } from '../api/types'
import { CommentEntry } from './CommentEntry'
import { toastFailed } from './Toast'
import { Button, Help } from './ui'

/** A branch's open review notes (a rejection's comment on a whole build, sc-11779), above its build's snapshots: each
 * holds every change on the branch until it's answered. Resolve settles it alone (the branch's newest build may have
 * nothing left to approve); the build's "Resolve and approve" settles it and approves. */
export function ReviewNotes({
  org,
  project,
  build,
  notes,
  canResolve,
}: {
  org: string
  project: string
  build: number
  notes: BuildNote[]
  canResolve: boolean
}) {
  const resolve = useResolveNote(org, project, build)
  return notes.map((t) => (
    <article key={t.id} className="thread review-note">
      <header className="thread-head">
        <strong>Review note</strong>
        <Help label="What does a review note do?">Blocks approving any change on this branch until it's resolved.</Help>
        {t.started_in_build != null && t.started_in_build !== build && (
          <span className="muted">
            on{' '}
            <Link to="/$org/$project/builds/$number" params={{ org, project, number: t.started_in_build }}>
              build #{t.started_in_build}
            </Link>
          </span>
        )}
        {canResolve && (
          <Button
            size="sm"
            variant="ghost"
            loading={resolve.isPending && resolve.variables === t.id}
            onClick={() => resolve.mutate(t.id, { onError: toastFailed })}
          >
            <CheckIcon size={14} /> Resolve
          </Button>
        )}
      </header>
      {t.comments.map((c) => (
        <CommentEntry key={c.id} c={c} />
      ))}
    </article>
  ))
}
