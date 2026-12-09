import { useEffect, useSyncExternalStore } from 'react'
import { CheckCircleIcon, WarningCircleIcon, XIcon } from '@phosphor-icons/react'
import { errorMessage } from '../api/client'
import './toast.css'

/** One short message that outlives a navigation (a deleted project's page is gone, so its toast shows on the next).
 * An error stays longer, and is read out at once: an action that failed says why here, so the button that started it
 * doesn't move. */
type Tone = 'success' | 'error'
/** A button in the toast, such as Undo: pressing it runs it and closes the toast. */
type ToastAction = { label: string; run: () => void }
type Toast = { id: number; text: string; tone: Tone; action?: ToastAction }

let current: Toast | null = null
let next = 1
const listeners = new Set<() => void>()
const emit = () => listeners.forEach((l) => l())

export function toast(text: string, tone: Tone = 'success', action?: ToastAction) {
  current = { id: next++, text, tone, action }
  emit()
}

/** A failed action's message, as an error toast. */
export const toastError = (text: string) => toast(text, 'error')
/** A failed request's message, as an error toast: the `onError` of a mutation. */
export const toastFailed = (e: unknown) => toastError(errorMessage(e))

function dismiss(id: number) {
  if (current?.id !== id) return
  current = null
  emit()
}

const subscribe = (l: () => void) => {
  listeners.add(l)
  return () => listeners.delete(l)
}

export function Toaster() {
  const t = useSyncExternalStore(subscribe, () => current)
  useEffect(() => {
    // The screenshots hold a toast open to take it (scripts/screenshots/capture.mjs `takeAction`).
    if (!t || document.documentElement.hasAttribute('data-hold-toasts')) return
    const timer = window.setTimeout(() => dismiss(t.id), t.tone === 'error' ? 10000 : 6000)
    return () => window.clearTimeout(timer)
  }, [t])
  return (
    <div className="toast-region" role="status" aria-live={t?.tone === 'error' ? 'assertive' : 'polite'}>
      {t && (
        <div className="toast" data-tone={t.tone} key={t.id}>
          {t.tone === 'error' ? (
            <WarningCircleIcon size={16} weight="fill" aria-hidden />
          ) : (
            <CheckCircleIcon size={16} weight="fill" aria-hidden />
          )}
          <span>{t.text}</span>
          {t.action && (
            <button
              type="button"
              className="toast-action"
              onClick={() => {
                dismiss(t.id)
                t.action?.run()
              }}
            >
              {t.action.label}
            </button>
          )}
          <button type="button" className="icon-btn" aria-label="Dismiss" onClick={() => dismiss(t.id)}>
            <XIcon size={14} />
          </button>
        </div>
      )}
    </div>
  )
}
