import { Link } from '@tanstack/react-router'
import type { BuildNote } from '../api/types'
import { CommentEntry } from './CommentEntry'

/** A branch's open review notes (a rejection's comment on a whole build, sc-11779), above its build's snapshots: each
 * holds every change on the branch until it's answered, and the build's "Resolve and approve" resolves it. */
export function ReviewNotes({ org, project, build, notes }: { org: string; project: string; build: number; notes: BuildNote[] }) {
  return notes.map((t) => (
    <article key={t.id} className="thread review-note">
      <header className="thread-head">
        <strong>Review note</strong>
        {t.started_in_build != null && t.started_in_build !== build && (
          <span className="muted">
            on{' '}
            <Link to="/$org/$project/builds/$number" params={{ org, project, number: t.started_in_build }}>
              build #{t.started_in_build}
            </Link>
          </span>
        )}
      </header>
      {t.comments.map((c) => (
        <CommentEntry key={c.id} c={c} />
      ))}
    </article>
  ))
}
