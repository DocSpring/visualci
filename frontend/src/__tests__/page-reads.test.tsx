import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, render, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useBuild } from '../api/build'
import { useProject } from '../api/hooks'
import { FakeSource } from './fake-event-source'

const PROJECT = '/api/ui/orgs/acme/projects/web'
const BUILD = `${PROJECT}/builds/7`

// A build page's reads: the project twice (the page and the crumbs share one query) and the build
function BuildPage() {
  const project = useProject('acme', 'web')
  useProject('acme', 'web')
  const build = useBuild('acme', 'web', 7)
  return <p>{project.data && build.data ? 'loaded' : 'loading'}</p>
}

let reads: string[] = []
beforeEach(() => {
  vi.stubGlobal('EventSource', FakeSource)
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path: string) => {
      reads.push(path)
      const body =
        path === PROJECT
          ? { project: { slug: 'web' }, builds: [], member: true }
          : { build: { number: 7, state: 'completed' }, snapshots: [], read_at: '2026-12-09T00:00:00Z' }
      return new Response(JSON.stringify(body), { headers: { 'content-type': 'application/json' } })
    }),
  )
})

afterEach(() => {
  reads = []
  FakeSource.all = []
  vi.unstubAllGlobals()
})

const count = (path: string) => reads.filter((r) => r === path).length

describe('a page view', () => {
  it('reads each thing once: its streams opening read nothing the page has just read', async () => {
    const view = render(
      <QueryClientProvider client={new QueryClient()}>
        <BuildPage />
      </QueryClientProvider>,
    )
    await waitFor(() => expect(view.container.textContent).toBe('loaded'))
    expect([count(PROJECT), count(BUILD)]).toEqual([1, 1])

    // The project's stream (one per useProject) and the build's open, each starting with a snapshot
    for (const source of FakeSource.all) {
      source.fire('open', FakeSource.OPEN)
      source.fire('snapshot')
    }
    await act(async () => {})
    expect([count(PROJECT), count(BUILD)]).toEqual([1, 1])

    // A change is read
    FakeSource.all.find((s) => s.url.endsWith('/builds/7'))!.fire('changed')
    await waitFor(() => expect(count(BUILD)).toBe(2))
    expect(count(PROJECT)).toBe(1)
  })
})
