import { type QueryClient, useQuery, useQueryClient } from '@tanstack/react-query'
import { useRef } from 'react'
import { get } from './client'
import { IMAGE_URL_TTL, buildPath, keys } from './hooks'
import { STREAM_BACKSTOP, live, livePath, useLive } from './live'
import type { BuildData, SnapshotRow } from './types'

/** How often an open page of a processing build reads all its snapshots again, between reads of only those that
 * changed: hints that come from other builds (approved elsewhere, matches, flaky) change without touching a row. */
export const FULL_READ_EVERY = 60_000

/** The rows of `next`, a read of only the snapshots that changed, merged into `prev`'s: changed rows replace theirs,
 * new ones are added. */
export function mergeRows(prev: SnapshotRow[], next: SnapshotRow[]): SnapshotRow[] {
  const changed = new Map(next.map((s) => [s.id, s]))
  const merged = prev.map((s) => changed.get(s.id) ?? s)
  const known = new Set(prev.map((s) => s.id))
  for (const s of next) if (!known.has(s.id)) merged.push(s)
  return merged
}

/**
 * Read a build for its page. While it processes, the page reads again on every change, so after a full read it asks
 * only for the snapshots that changed since (`?since=`, the last read's `read_at`; sc-10101) and merges them in. It
 * reads everything when `full` says so (the first read, the stream opening again, a whole read called off), once the
 * build is done (the server reads a finished build whole too), every
 * {@link FULL_READ_EVERY}, and when the merged list's length isn't the build's count (a snapshot came or went).
 */
export async function readBuild(
  qc: QueryClient,
  org: string,
  project: string,
  n: number,
  state: { full: boolean; lastFull: number },
  signal?: AbortSignal,
): Promise<BuildData> {
  const path = buildPath(org, project, n)
  const prev = qc.getQueryData<BuildData>(keys.build(org, project, n))
  const readAll = async () => {
    const data = await get<BuildData>(path)
    // A read that was called off (a newer one took its place) never reaches the page: the next one is whole.
    if (signal?.aborted) state.full = true
    else state.lastFull = Date.now()
    return data
  }
  if (
    state.full ||
    !prev?.read_at ||
    !live(prev.build.state) ||
    Date.now() - state.lastFull > FULL_READ_EVERY
  ) {
    state.full = false
    try {
      return await readAll()
    } catch (e) {
      state.full = true
      throw e
    }
  }
  const data = await get<BuildData>(`${path}?since=${encodeURIComponent(prev.read_at)}`)
  if (!data.partial) return data
  const snapshots = mergeRows(prev.snapshots, data.snapshots)
  if (snapshots.length !== data.count) return readAll()
  return { ...data, snapshots, partial: undefined, count: undefined }
}

export function useBuild(org: string, project: string, n: number) {
  const qc = useQueryClient()
  const state = useRef({ full: true, lastFull: 0 })
  // The build's stream says when it, its snapshots or its pull request's changes change; without one, poll while
  // it's in progress. The stream's first event (it opened, or opened again) asks for a full read: changes may have
  // been missed meanwhile.
  const streaming = useLive(
    livePath(buildPath(org, project, n)),
    [keys.build(org, project, n), ['snapshot', org, project, n], ['pull', org, project]],
    () => {
      state.current.full = true
    },
  )
  return useQuery({
    queryKey: keys.build(org, project, n),
    queryFn: ({ signal }) => readBuild(qc, org, project, n, state.current, signal),
    staleTime: 30_000,
    refetchInterval: (q) => (live(q.state.data?.build.state) ? (streaming ? STREAM_BACKSTOP : 3000) : IMAGE_URL_TTL),
  })
}
