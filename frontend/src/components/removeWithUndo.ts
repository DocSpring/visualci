import { useRemovePageException, useRestorePageException, type PageExceptionKind } from '../api/pageExceptions'
import { toast, toastFailed } from './Toast'

/**
 * Remove an also accepted version or an ignored change, then a toast with Undo, which puts it back as it was
 * (sc-11457). The same in the project's settings and beside an ignored page. `onRemoved` and `onRestored` let the
 * caller follow along (the ignored page hides who added it, then shows it again).
 */
export function useRemoveWithUndo(org: string, project: string) {
  const remove = useRemovePageException(org, project)
  const restore = useRestorePageException(org, project)
  const run = (kind: PageExceptionKind, id: number, on: { removed?: () => void; restored?: () => void } = {}) =>
    remove.mutate(
      { kind, id },
      {
        onSuccess: ({ undo }) => {
          on.removed?.()
          toast('Removed. Later builds review changes here again.', 'success', {
            label: 'Undo',
            run: () => restore.mutate({ kind, undo }, { onSuccess: () => on.restored?.(), onError: toastFailed }),
          })
        },
        onError: toastFailed,
      },
    )
  return { run, remove }
}
