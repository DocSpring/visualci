import { GitPullRequestIcon } from '@phosphor-icons/react'
import './branch-name.css'

/** A build's branch. A merge queue's own branch (`gh-readonly-queue/main/pr-41-<commit>`) reads as the queue and the
 * pull request it was made for, with the full name on hover: the raw name ran off a phone's screen. */
export function BranchName({ branch, queuedPr, fallback = 'unknown', muted = false }: {
  branch: string
  queuedPr?: number | null
  fallback?: string
  muted?: boolean
}) {
  if (queuedPr == null) {
    // The full name on hover: a phone's build list cuts a long one short.
    return (
      <span className={muted ? 'mono muted branch-name' : 'mono branch-name'} title={branch || undefined}>
        {branch || fallback}
      </span>
    )
  }
  return (
    <span className="queue-branch" title={branch}>
      <span className={muted ? 'muted' : undefined}>Merge queue</span>
      <span className="muted mono pr">
        <GitPullRequestIcon size={13} aria-hidden />
        {queuedPr}
      </span>
    </span>
  )
}
