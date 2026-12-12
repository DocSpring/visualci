import { type ReactNode, useState } from 'react'
import { CaretDownIcon, CheckIcon, XIcon } from '@phosphor-icons/react'
import type { useReview } from '../api/hooks'
import type { BuildDetail, ChangeGroup, SnapshotRow } from '../api/types'
import { plural } from '../lib/format'
import { reviewable } from '../lib/review'
import { Pill, ReviewPill } from './ui'
import { ImageThumb } from './Thumbs'
import { Help, Tooltip } from './Tooltip'
import './change-group.css'

/** One row for snapshots that changed in exactly the same way (sc-12357): the first one's thumbnail, how many there
 * are, approve and reject for all of them, and the snapshots themselves when opened. */
export function ChangeGroupItem({
  build,
  group,
  members,
  onExpired,
  review,
  send,
  canReview,
  held,
  children,
}: {
  build: BuildDetail
  group: ChangeGroup
  members: SnapshotRow[]
  onExpired: () => void
  review: ReturnType<typeof useReview>
  send: (v: { action: 'approve' | 'reject'; group: string }) => void
  canReview: boolean
  /** Why approving is held (an open review note on the branch): the ✓ is disabled and says so. */
  held?: string
  /** The members' own rows, shown when the group is opened. */
  children: ReactNode
}) {
  const [open, setOpen] = useState(false)
  const first = members[0]
  const busy = review.isPending && review.variables?.group === group.id
  const reviews = new Set(members.map((s) => s.review ?? null))
  const one = reviews.size === 1 ? [...reviews][0] : undefined
  const others = group.count - 2
  const names =
    group.count === 2 ? `${first.name} and ${members[1]?.name}` : `${first.name}, ${members[1]?.name} and ${others} more`
  return (
    <li className="snap-item change-group" data-review={one ?? undefined}>
      <div className="snap-link">
        <button
          type="button"
          className="change-group-toggle change-group-thumb"
          tabIndex={-1}
          aria-hidden
          onClick={() => setOpen(!open)}
        >
          <ImageThumb s={first} large onExpired={onExpired} />
        </button>
        <span className="snap-body">
          <span className="snap-name">
            <button type="button" className="change-group-toggle" aria-expanded={open} onClick={() => setOpen(!open)}>
              Same change in {plural(group.count, 'snapshot')}
              <CaretDownIcon size={13} weight="bold" className="change-group-caret" aria-hidden />
            </button>
            <Help label="About change groups">
              Approving or rejecting here covers all {group.count}. Open the group to review them one by one.
            </Help>
          </span>
          <span className="snap-sub muted mono">{names}</span>
        </span>
      </div>
      <span className="snap-side">
        {one !== undefined ? (
          <ReviewPill review={one} />
        ) : (
          <Pill tone="neutral">
            {group.count - group.unreviewed} of {group.count} reviewed
          </Pill>
        )}
        {canReview && reviewable(build, first) && (
          <span className="snap-review">
            <Tooltip content={held ?? `Approve all ${group.count}: this change is intended, and their new images become the baselines.`}>
              <button
                type="button"
                className="icon-btn icon-btn-approve"
                aria-pressed={one === 'approved'}
                aria-label={`Approve all ${group.count} with this change`}
                disabled={busy || !!held}
                onClick={() => send({ action: 'approve', group: group.id })}
              >
                <CheckIcon size={16} weight="bold" />
              </button>
            </Tooltip>
            <Tooltip content={`Reject all ${group.count}: this change is a mistake, and the build fails its check.`}>
              <button
                type="button"
                className="icon-btn icon-btn-reject"
                aria-pressed={one === 'rejected'}
                aria-label={`Reject all ${group.count} with this change`}
                disabled={busy}
                onClick={() => send({ action: 'reject', group: group.id })}
              >
                <XIcon size={16} weight="bold" />
              </button>
            </Tooltip>
          </span>
        )}
      </span>
      {open && <ul className="snap-list change-group-members">{children}</ul>}
    </li>
  )
}
