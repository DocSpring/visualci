import { type QueryKey, useQueryClient } from '@tanstack/react-query'
import { useEffect, useState } from 'react'

/**
 * Follow a page's live stream (`…/live`, server-sent events): read `keys` again whenever the server says `changed`,
 * and after each reconnection, since nothing missed meanwhile is replayed. Returns whether the stream is open, so the
 * page polls only while it isn't (a server without live updates answers 404, and the browser stops trying).
 */
export function useLive(path: string | null, keys: readonly QueryKey[]): boolean {
  const qc = useQueryClient()
  const [open, setOpen] = useState(false)
  const id = JSON.stringify(keys)
  useEffect(() => {
    if (!path || typeof EventSource === 'undefined') return
    const source = new EventSource(path)
    let opened = false
    const refresh = () => {
      for (const queryKey of JSON.parse(id) as QueryKey[]) void qc.invalidateQueries({ queryKey })
    }
    source.addEventListener('open', () => {
      if (opened) refresh()
      opened = true
      setOpen(true)
    })
    source.addEventListener('changed', refresh)
    source.addEventListener('error', () => setOpen(source.readyState === EventSource.OPEN))
    return () => {
      source.close()
      setOpen(false)
    }
  }, [path, id, qc])
  return open
}
