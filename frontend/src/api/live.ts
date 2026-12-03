import { type QueryKey, useQueryClient } from '@tanstack/react-query'
import { useEffect, useState } from 'react'

/** How long a page waits before opening its stream again after the server refused it or closed it for good. */
export const REOPEN_AFTER_MS = 30_000

/**
 * Follow a page's live stream (server-sent events under `/api/ui/live`): read `keys` again when the stream opens (its
 * first event, `snapshot`, so a reconnection never misses what changed meanwhile) and whenever it says `changed`.
 * Returns whether the stream is open, so the page polls only while it isn't. When the server refuses the stream (a
 * limit's 429, or an older server's 404) the browser gives up on it, and the page opens it again after
 * {@link REOPEN_AFTER_MS}.
 */
export function useLive(path: string | null, keys: readonly QueryKey[]): boolean {
  const qc = useQueryClient()
  const [open, setOpen] = useState(false)
  const id = JSON.stringify(keys)
  useEffect(() => {
    if (!path || typeof EventSource === 'undefined') return
    let source: EventSource | null = null
    let reopen: ReturnType<typeof setTimeout> | undefined
    const refresh = () => {
      for (const queryKey of JSON.parse(id) as QueryKey[]) void qc.invalidateQueries({ queryKey })
    }
    const connect = () => {
      const s = new EventSource(path)
      source = s
      s.addEventListener('open', () => setOpen(true))
      s.addEventListener('snapshot', refresh)
      s.addEventListener('changed', refresh)
      s.addEventListener('error', () => {
        setOpen(s.readyState === EventSource.OPEN)
        // CONNECTING: the browser reconnects by itself. CLOSED: it won't, so try again later.
        if (s.readyState === EventSource.CLOSED && reopen === undefined) {
          reopen = setTimeout(() => {
            reopen = undefined
            connect()
          }, REOPEN_AFTER_MS)
        }
      })
    }
    connect()
    return () => {
      clearTimeout(reopen)
      source?.close()
      setOpen(false)
    }
  }, [path, id, qc])
  return open
}
