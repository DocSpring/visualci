import { useState } from 'react'
import { useParams } from '@tanstack/react-router'
import type { IgnoredBy as By } from '../api/pageExceptions'
import { useRemovePageException } from '../api/pageExceptions'
import { Ago, Button } from './ui'
import { toastFailed } from './Toast'
import './ignored-by.css'

/**
 * Beside an ignored page's pill: who ignored changes in these areas and when, and Remove for whoever may review, so
 * the undo is where the ignored page is (Nathan, 9 Dec 2026). Removing it leaves this build as it was compared: later
 * builds review changes here again.
 */
export function IgnoredBy({ by, canRemove }: { by: By; canRemove: boolean }) {
  const { org, project } = useParams({ strict: false }) as { org: string; project: string }
  const remove = useRemovePageException(org, project)
  const [removed, setRemoved] = useState(false)
  if (removed) return <span className="muted ignored-by">Removed: later builds review changes here again.</span>
  const who = by.added_agent && by.added_by ? `${by.added_agent} for ${by.added_by}` : (by.added_by ?? by.added_agent)
  return (
    <span className="muted ignored-by">
      <span>
        {who ? `Added by ${who}, ` : 'Added '}
        <Ago at={by.added_at} />
      </span>
      {canRemove && (
        <Button
          size="sm"
          loading={remove.isPending}
          onClick={() =>
            remove.mutate({ kind: 'ignore', id: by.id }, { onSuccess: () => setRemoved(true), onError: toastFailed })
          }
        >
          Remove
        </Button>
      )}
    </span>
  )
}
