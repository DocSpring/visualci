import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, render } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { REOPEN_AFTER_MS, useLive } from '../api/live'

// A stand-in for the browser's EventSource that the test drives.
class FakeSource {
  static CONNECTING = 0
  static OPEN = 1
  static CLOSED = 2
  static all: FakeSource[] = []
  readyState = FakeSource.CONNECTING
  closed = false
  listeners: Record<string, (() => void)[]> = {}
  constructor(readonly url: string) {
    FakeSource.all.push(this)
  }
  static get last(): FakeSource | undefined {
    return FakeSource.all[FakeSource.all.length - 1]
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

beforeEach(() => {
  vi.stubGlobal('EventSource', FakeSource)
})

afterEach(() => {
  FakeSource.all = []
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

function Page({ path, onOpen }: { path: string | null; onOpen?: () => void }) {
  const open = useLive(
    path,
    [
      ['project', 'acme', 'web'],
      ['pull', 'acme', 'web'],
    ],
    onOpen,
  )
  return <p>{open ? 'live' : 'polling'}</p>
}

function setup(path: string | null, onOpen?: () => void) {
  const qc = new QueryClient()
  const invalidate = vi.spyOn(qc, 'invalidateQueries')
  const view = render(
    <QueryClientProvider client={qc}>
      <Page path={path} onOpen={onOpen} />
    </QueryClientProvider>,
  )
  return { invalidate, view }
}

const keysOf = (invalidate: { mock: { calls: unknown[][] } }) =>
  invalidate.mock.calls.map((c) => (c[0] as { queryKey: unknown } | undefined)?.queryKey)

describe('a page following its live stream', () => {
  it('reads its data again on the opening snapshot and on each change', async () => {
    const { invalidate, view } = setup('/api/ui/live/orgs/acme/projects/web')
    const source = FakeSource.last!
    expect(source.url).toBe('/api/ui/live/orgs/acme/projects/web')
    expect(view.container.textContent).toBe('polling')

    source.fire('open', FakeSource.OPEN)
    expect(view.container.textContent).toBe('live')
    source.fire('snapshot')
    expect(keysOf(invalidate)).toEqual([
      ['project', 'acme', 'web'],
      ['pull', 'acme', 'web'],
    ])

    await act(async () => {})
    invalidate.mockClear()
    source.fire('changed')
    expect(invalidate).toHaveBeenCalledTimes(2)

    view.unmount()
    expect(source.closed).toBe(true)
  })

  it('says the stream opened before the read its snapshot starts, and not on a change', async () => {
    const order: string[] = []
    const { invalidate } = setup('/api/ui/live/orgs/acme/projects/web', () => order.push('opened'))
    invalidate.mockImplementation(async () => void order.push('read'))
    const source = FakeSource.last!
    source.fire('open', FakeSource.OPEN)
    source.fire('snapshot')
    await act(async () => {})
    source.fire('changed')
    await act(async () => {})
    expect(order).toEqual(['opened', 'read', 'read', 'read', 'read'])
  })

  it('reads once more after a slow read, however many changes arrived during it', async () => {
    const { invalidate } = setup('/api/ui/live/orgs/acme/projects/web')
    const reads: (() => void)[] = []
    invalidate.mockImplementation(() => new Promise<void>((done) => reads.push(done)))
    const source = FakeSource.last!
    source.fire('open', FakeSource.OPEN)
    source.fire('snapshot')
    expect(invalidate).toHaveBeenCalledTimes(2)
    for (let i = 0; i < 5; i++) source.fire('changed')
    expect(invalidate).toHaveBeenCalledTimes(2)
    await act(async () => reads.splice(0).forEach((done) => done()))
    expect(invalidate).toHaveBeenCalledTimes(4)
    await act(async () => reads.splice(0).forEach((done) => done()))
    expect(invalidate).toHaveBeenCalledTimes(4)
    source.fire('changed')
    expect(invalidate).toHaveBeenCalledTimes(6)
  })

  it('polls while the browser reconnects, and reads again on the new snapshot', async () => {
    const { invalidate, view } = setup('/api/ui/live/orgs/acme/projects/web')
    const source = FakeSource.last!
    source.fire('open', FakeSource.OPEN)
    source.fire('error', FakeSource.CONNECTING)
    expect(view.container.textContent).toBe('polling')
    await act(async () => {})
    invalidate.mockClear()
    source.fire('open', FakeSource.OPEN)
    source.fire('snapshot')
    expect(invalidate).toHaveBeenCalledTimes(2)
    expect(view.container.textContent).toBe('live')
  })

  it('keeps polling when the server refuses the stream, and opens it again later', () => {
    vi.useFakeTimers()
    const { view } = setup('/api/ui/live/orgs/acme/projects/web')
    FakeSource.last!.fire('error', FakeSource.CLOSED)
    expect(view.container.textContent).toBe('polling')
    expect(FakeSource.all).toHaveLength(1)
    act(() => vi.advanceTimersByTime(REOPEN_AFTER_MS))
    expect(FakeSource.all).toHaveLength(2)
    FakeSource.last!.fire('open', FakeSource.OPEN)
    expect(view.container.textContent).toBe('live')
    view.unmount()
    expect(FakeSource.last!.closed).toBe(true)
  })

  it('opens nothing without a path', () => {
    setup(null)
    expect(FakeSource.all).toHaveLength(0)
  })
})
