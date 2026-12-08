import { type QueryKey, useQueryClient } from '@tanstack/react-query'
import { useEffect, useRef, useState } from 'react'

/** Whether a build in this state is still changing. */
export const live = (state: string | undefined) => state === 'receiving' || state === 'processing'
/** While a stream is open, an in-progress build is still read now and then, in case the stream stopped hearing. */
export const STREAM_BACKSTOP = 60_000

/** Each page's live stream: the same path under /api/ui/live. */
export const livePath = (path: string) => path.replace(/^\/api\/ui\//, '/api/ui/live/')

/** How long a page waits before opening its stream again after the server refused it or closed it for good. */
export const REOPEN_AFTER_MS = 30_000

/**
 * Follow a page's live stream (server-sent events under `/api/ui/live`): read `keys` again when the stream opens (its
 * first event, `snapshot`, so a reconnection never misses what changed meanwhile) and whenever it says `changed`.
 * `onOpen` runs as the stream opens (or opens again), before that read: a page that reads only what changed reads
 * everything then. Returns whether the stream is open, so the page polls only while it isn't. When the server refuses the stream (a
 * limit's 429, or an older server's 404) the browser gives up on it, and the page opens it again after
 * {@link REOPEN_AFTER_MS}.
 *
 * One read at a time: a change that arrives while the page is still reading (a large build takes seconds) makes one
 * more read when that one ends, however many changes arrived. Starting again on each change would leave the earlier
 * requests running on the server (they can't be called off), so a few open tabs on a busy build kept web reading it
 * back to back (sc-10076).
 */
export function useLive(path: string | null, keys: readonly QueryKey[], onOpen?: () => void): boolean {
  const qc = useQueryClient()
  const [open, setOpen] = useState(false)
  const opened = useRef(onOpen)
  opened.current = onOpen
  const id = JSON.stringify(keys)
  useEffect(() => {
    if (!path || typeof EventSource === 'undefined') return
    let source: EventSource | null = null
    let reopen: ReturnType<typeof setTimeout> | undefined
    let reading = false
    let again = false
    let gone = false
    const refresh = async () => {
      if (reading) {
        again = true
        return
      }
      reading = true
      try {
        do {
          again = false
          await Promise.all(
            (JSON.parse(id) as QueryKey[]).map((queryKey) => qc.invalidateQueries({ queryKey }).catch(() => {})),
          )
        } while (again && !gone)
      } finally {
        reading = false
      }
    }
    const onChange = () => void refresh()
    const connect = () => {
      const s = new EventSource(path)
      source = s
      s.addEventListener('open', () => setOpen(true))
      s.addEventListener('snapshot', () => {
        opened.current?.()
        onChange()
      })
      s.addEventListener('changed', onChange)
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
      gone = true
      clearTimeout(reopen)
      source?.close()
      setOpen(false)
    }
  }, [path, id, qc])
  return open
}
