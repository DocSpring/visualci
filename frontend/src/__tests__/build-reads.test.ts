import { QueryClient } from '@tanstack/react-query'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { FULL_READ_EVERY, mergeRows, readBuild } from '../api/build'
import { get } from '../api/client'
import { keys } from '../api/hooks'
import type { BuildData, SnapshotRow } from '../api/types'

vi.mock('../api/client', async (actual) => ({ ...(await actual<object>()), get: vi.fn() }))
const mockGet = vi.mocked(get)

const row = (id: string, state = 'pending') => ({ id, name: id, state }) as unknown as SnapshotRow
const data = (snapshots: SnapshotRow[], extra: Partial<BuildData> = {}) =>
  ({ build: { state: 'processing' }, snapshots, read_at: 't1', ...extra }) as unknown as BuildData

describe('mergeRows', () => {
  it('replaces changed rows in place and adds new ones', () => {
    const merged = mergeRows([row('a'), row('b'), row('c')], [row('b', 'changed'), row('d')])
    expect(merged.map((s) => `${s.id}:${s.state}`)).toEqual(['a:pending', 'b:changed', 'c:pending', 'd:pending'])
  })
})

describe('readBuild', () => {
  let qc: QueryClient
  const key = keys.build('acme', 'web', 1)
  beforeEach(() => {
    qc = new QueryClient()
    mockGet.mockReset()
  })

  it('reads whole first, then only what changed since the last read, merged', async () => {
    const state = { full: true, lastFull: 0 }
    mockGet.mockResolvedValueOnce(data([row('a'), row('b')]))
    qc.setQueryData(key, await readBuild(qc, 'acme', 'web', 1, state))
    expect(mockGet).toHaveBeenLastCalledWith('/api/ui/orgs/acme/projects/web/builds/1')

    mockGet.mockResolvedValueOnce(data([row('b', 'changed')], { partial: true, count: 2, read_at: 't2' }))
    const next = await readBuild(qc, 'acme', 'web', 1, state)
    expect(mockGet).toHaveBeenLastCalledWith('/api/ui/orgs/acme/projects/web/builds/1?since=t1')
    expect(next.snapshots.map((s) => s.state)).toEqual(['pending', 'changed'])
    expect(next.read_at).toBe('t2')
    expect(next.partial).toBeUndefined()
  })

  it('reads whole again when the counts disagree, the stream reopened, a minute passed or the build is done', async () => {
    const state = { full: false, lastFull: Date.now() }
    qc.setQueryData(key, data([row('a')]))
    mockGet
      .mockResolvedValueOnce(data([row('b')], { partial: true, count: 3 }))
      .mockResolvedValueOnce(data([row('a'), row('b'), row('c')]))
    expect((await readBuild(qc, 'acme', 'web', 1, state)).snapshots).toHaveLength(3)
    expect(mockGet.mock.calls.map((c) => c[0])).toEqual([
      '/api/ui/orgs/acme/projects/web/builds/1?since=t1',
      '/api/ui/orgs/acme/projects/web/builds/1',
    ])

    for (const [why, prepare] of [
      ['stream reopened', () => (state.full = true)],
      ['a minute passed', () => (state.lastFull = Date.now() - FULL_READ_EVERY - 1)],
      ['build done', () => qc.setQueryData(key, data([row('a')], { build: { state: 'completed' } } as never))],
    ] as const) {
      qc.setQueryData(key, data([row('a')]))
      state.full = false
      state.lastFull = Date.now()
      prepare()
      mockGet.mockReset()
      mockGet.mockResolvedValueOnce(data([row('a')]))
      await readBuild(qc, 'acme', 'web', 1, state)
      expect(mockGet, why).toHaveBeenLastCalledWith('/api/ui/orgs/acme/projects/web/builds/1')
      expect(state.full, why).toBe(false)
    }
  })

  it('reads whole next time when a whole read was called off', async () => {
    const state = { full: true, lastFull: 0 }
    const off = new AbortController()
    mockGet.mockImplementationOnce(async () => {
      off.abort()
      return data([row('a')])
    })
    await readBuild(qc, 'acme', 'web', 1, state, off.signal)
    expect(state).toEqual({ full: true, lastFull: 0 })
  })

  it('reads whole next time when a whole read fails', async () => {
    const state = { full: true, lastFull: 0 }
    mockGet.mockRejectedValueOnce(new Error('offline'))
    await expect(readBuild(qc, 'acme', 'web', 1, state)).rejects.toThrow('offline')
    expect(state.full).toBe(true)
  })
})
