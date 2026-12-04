import { useEffect, useSyncExternalStore } from 'react'
import { CheckCircleIcon, XIcon } from '@phosphor-icons/react'

/** One short message that outlives a navigation (a deleted project's page is gone, so its toast shows on the next). */
type Toast = { id: number; text: string }

let current: Toast | null = null
let next = 1
const listeners = new Set<() => void>()
const emit = () => listeners.forEach((l) => l())

export function toast(text: string) {
  current = { id: next++, text }
  emit()
}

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
    if (!t) return
    const timer = window.setTimeout(() => dismiss(t.id), 6000)
    return () => window.clearTimeout(timer)
  }, [t])
  return (
    <div className="toast-region" role="status" aria-live="polite">
      {t && (
        <div className="toast" key={t.id}>
          <CheckCircleIcon size={16} weight="fill" aria-hidden />
          <span>{t.text}</span>
          <button type="button" className="icon-btn" aria-label="Dismiss" onClick={() => dismiss(t.id)}>
            <XIcon size={14} />
          </button>
        </div>
      )}
    </div>
  )
}
