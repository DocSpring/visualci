import { Suspense, lazy, type ReactNode } from 'react'
import { RobotIcon } from '@phosphor-icons/react'
import type { ThreadComment } from '../api/thread-types'
import { Ago, Skeleton } from './ui'
import { loadCommentMarkdown } from './commentMarkdownLoad'

// The Markdown parser loads when a snapshot has comments (withCommentMarkdown), not with every page. Should it still be
// on its way, each comment keeps its space with a skeleton, never its raw Markdown.
const CommentMarkdown = lazy(() => loadCommentMarkdown().then((m) => ({ default: m.CommentMarkdown })))

/** One comment in a thread: who wrote it and when (with `actions` after), then its Markdown. A snapshot's threads and a
 * build's review notes show comments alike. */
export function CommentEntry({ c, actions }: { c: ThreadComment; actions?: ReactNode }) {
  return (
    <div className="comment">
      <div className="comment-meta">
        {c.author.kind === 'agent' && <RobotIcon size={14} aria-label="An agent" />}
        <strong>{c.author.kind === 'agent' ? (c.author.agent ?? 'An agent') : (c.author.name ?? 'Someone')}</strong>
        {c.author.kind === 'agent' && c.author.name && <span className="muted">for {c.author.name}</span>}
        <span className="muted">
          <Ago at={c.created_at} />
        </span>
        {actions}
      </div>
      <div className="comment-body">
        <Suspense fallback={<Skeleton lines={Math.min(6, c.body.split('\n').length + Math.floor(c.body.length / 70))} />}>
          <CommentMarkdown text={c.body} />
        </Suspense>
      </div>
    </div>
  )
}
