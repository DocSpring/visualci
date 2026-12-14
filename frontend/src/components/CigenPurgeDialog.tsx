import { useEffect, useRef } from 'react'
import { type CigenPurge, useCigenPurge } from '../api/cigen'
import { errorMessage } from '../api/client'
import { toast } from './Toast'
import { Button } from './ui'

/** A purge waiting for its confirmation: what it deletes, said in words (`title`), and how many passes it takes. */
export type PendingPurge = { what: CigenPurge; title: string; passes?: number }

/** Confirms a purge of an owner's passes. Open while `pending` is set; `onClose` clears it. */
export function CigenPurgeDialog({ owner, pending, onClose }: { owner: string; pending: PendingPurge | null; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const purge = useCigenPurge(owner)
  useEffect(() => {
    if (pending && !dialog.current?.open) dialog.current?.showModal()
    if (!pending && dialog.current?.open) dialog.current.close()
  }, [pending])
  const close = () => {
    purge.reset()
    onClose()
  }
  return (
    <dialog ref={dialog} className="confirm-dialog" aria-labelledby="cigen-purge-title" onClose={close}>
      {pending && (
        <form
          method="dialog"
          onSubmit={(e) => {
            e.preventDefault()
            purge.mutate(pending.what, {
              onSuccess: (r) => {
                toast(`Purged ${r.purged.toLocaleString('en-US')} ${r.purged === 1 ? 'pass' : 'passes'}`)
                close()
              },
            })
          }}
        >
          <h2 id="cigen-purge-title">{pending.title}</h2>
          <p className="confirm-note">
            The jobs these passes skipped run again on their next push. Each job records a new pass when it passes.
          </p>
          {purge.isError && <p className="field-error">{errorMessage(purge.error)}</p>}
          <div className="form-actions">
            <Button type="button" variant="ghost" onClick={close}>
              Cancel
            </Button>
            <Button type="submit" variant="danger" loading={purge.isPending}>
              {/* unshot: "Purge passes" confirms a job's or a key prefix's purge, whose count isn't known; the shot is a repository's */}
              {pending.passes != null ? `Purge ${pending.passes.toLocaleString('en-US')} passes` : 'Purge passes'}
            </Button>
          </div>
        </form>
      )}
    </dialog>
  )
}
