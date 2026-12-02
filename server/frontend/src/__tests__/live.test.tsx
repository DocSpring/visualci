import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, render } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { useLive } from '../api/live'

// A stand-in for the browser's EventSource that the test drives.
class FakeSource {
  static CONNECTING = 0
  static OPEN = 1
  static CLOSED = 2
  static last: FakeSource | null = null
  readyState = FakeSource.CONNECTING
  closed = false
  listeners: Record<string, (() => void)[]> = {}
  constructor(readonly url: string) {
    FakeSource.last = this
  }
  addEventListener(name: string, fn: () => void) {
    ;(this.listeners[name] ??= []).push(fn)
  }
  close() {
    this.closed = true
    this.readyState = FakeSource.CLOSED
  }
  fire(name: string, state?: number) {
    if (state !== undefined) this.readyState = state
    act(() => this.listeners[name]?.forEach((fn) => fn()))
  }
}
vi.stubGlobal('EventSource', FakeSource)

afterEach(() => {
  FakeSource.last = null
})

function Page({ path }: { path: string | null }) {
  const open = useLive(path, [['project', 'acme', 'web'], ['pull', 'acme', 'web']])
  return <p>{open ? 'live' : 'polling'}</p>
}

function setup(path: string | null) {
  const qc = new QueryClient()
  const invalidate = vi.spyOn(qc, 'invalidateQueries')
  const view = render(
    <QueryClientProvider client={qc}>
      <Page path={path} />
    </QueryClientProvider>,
  )
  return { invalidate, view }
}

describe('a page following its live stream', () => {
  it('reads its data again on each change, and after a reconnection', () => {
    const { invalidate, view } = setup('/api/ui/orgs/acme/projects/web/live')
    const source = FakeSource.last!
    expect(source.url).toBe('/api/ui/orgs/acme/projects/web/live')
    expect(view.container.textContent).toBe('polling')

    source.fire('open', FakeSource.OPEN)
    expect(view.container.textContent).toBe('live')
    expect(invalidate).not.toHaveBeenCalled()

    source.fire('changed')
    expect(invalidate.mock.calls.map((c) => c[0]?.queryKey)).toEqual([
      ['project', 'acme', 'web'],
      ['pull', 'acme', 'web'],
    ])

    invalidate.mockClear()
    source.fire('error', FakeSource.CONNECTING)
    expect(view.container.textContent).toBe('polling')
    source.fire('open', FakeSource.OPEN)
    expect(invalidate).toHaveBeenCalledTimes(2)
    expect(view.container.textContent).toBe('live')

    view.unmount()
    expect(source.closed).toBe(true)
  })

  it('keeps polling when the server has no live updates', () => {
    const { view } = setup('/api/ui/orgs/acme/projects/web/live')
    FakeSource.last!.fire('error', FakeSource.CLOSED)
    expect(view.container.textContent).toBe('polling')
  })

  it('opens nothing without a path', () => {
    setup(null)
    expect(FakeSource.last).toBeNull()
  })
})
