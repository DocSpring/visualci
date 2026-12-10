import { type Query, type QueryClient, type QueryKey, useQueryClient } from '@tanstack/react-query'
import { useEffect, useRef, useState } from 'react'
import { earlyReadsAt } from './client'
import { LOCAL } from '../lib/local'

/** Whether a build in this state is still changing. */
export const live = (state: string | undefined) => state === 'receiving' || state === 'processing'
/** While a stream is open, an in-progress build is still read now and then, in case the stream stopped hearing. */
export const STREAM_BACKSTOP = 60_000

/** Each page's live stream: the same path under /api/ui/live. */
export const livePath = (path: string) => path.replace(/^\/api\/ui\//, '/api/ui/live/')

/** On a stream's first `snapshot`, a query read this long before the page opened the stream (or still being read) is
 * current: the page has just read it. The server listens for changes from the moment the stream opens, so only a change
 * in that moment could be missed; a reconnection reads everything. */
const FRESH_MS = 1_000

/** By this long after the page's early reads started, any data they brought arrived long before a stream opens. */
const EARLY_DATA_MS = 60_000

/** The queries `keys` name that the stream's first `snapshot` should read again: none the page read just now. Data
 * from the page's early reads (`index.html`) arrives late but was read on the server as the page opened: when that was
 * more than {@link FRESH_MS} before the stream (a slow load), every query is read again. */
function staleAtOpen(qc: QueryClient, keys: readonly QueryKey[], openedAt: number): Query[] {
  const since = openedAt - FRESH_MS
  const early = earlyReadsAt()
  const all = early !== undefined && early < since && openedAt - early < EARLY_DATA_MS
  return keys
    .flatMap((queryKey) => qc.getQueryCache().findAll({ queryKey }))
    .filter((q) => all || (q.state.fetchStatus !== 'fetching' && q.state.dataUpdatedAt < since))
}

/** How long a page waits before opening its stream again after the server refused it or closed it for good. */
export const REOPEN_AFTER_MS = 30_000

/**
 * Follow a page's live stream (server-sent events under `/api/ui/live`): read `keys` again when the stream opens (its
 * first event, `snapshot`, so a reconnection never misses what changed meanwhile) and whenever it says `changed`. The
 * first time a page's stream opens, what the page has just read isn't read again ({@link staleAtOpen}): a build page
 * read its project three times and its build twice (sc-11292). `onOpen` runs before a `snapshot`'s read, when it reads
 * anything: a page that reads only what changed reads everything then. Returns whether the stream is open, so the page polls only while it isn't. When the server refuses the stream (a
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
    // `visualci review` serves one finished run: nothing changes on its own, so there's no stream
    if (!path || LOCAL || typeof EventSource === 'undefined') return
    let source: EventSource | null = null
    let reopen: ReturnType<typeof setTimeout> | undefined
    let reading = false
    let again = false
    let gone = false
    // When the page first opened its stream: undefined once its first `snapshot` has come
    let firstOpen: number | undefined = Date.now()
    const all = () => (JSON.parse(id) as QueryKey[]).map((queryKey) => ({ queryKey, exact: false }))
    // Read `these` again (every key's queries unless named), then once more if anything changed meanwhile
    const refresh = async (these = all()) => {
      if (reading) {
        again = true
        return
      }
      reading = true
      try {
        let next = these
        do {
          again = false
          await Promise.all(next.map((filter) => qc.invalidateQueries(filter).catch(() => {})))
          next = all()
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
        const openedAt = firstOpen
        firstOpen = undefined
        const stale = openedAt === undefined ? null : staleAtOpen(qc, JSON.parse(id) as QueryKey[], openedAt)
        if (stale?.length === 0) return
        opened.current?.()
        void refresh(stale?.map((q) => ({ queryKey: q.queryKey, exact: true })))
      })
      s.addEventListener('changed', onChange)
      s.addEventListener('error', () => {
        setOpen(s.readyState === EventSource.OPEN)
        // CONNECTING: the browser reconnects by itself. CLOSED: it won't, so try again later.
        if (s.readyState === EventSource.CLOSED && reopen === undefined) {
          reopen = setTimeout(() => {
            reopen = undefined
            // What the page read before can't count as fresh for a stream that opens this late
            firstOpen = undefined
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
