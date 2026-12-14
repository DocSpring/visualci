import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { DevicePage, expiresIn } from '../pages/DevicePage'

/** The page at /device?code=XKTX-ZLCW, its GET answering `shown` and its POST answering `decided`. */
function open(shown: [number, object], decided: [number, object] = [200, { ok: true }]) {
  window.history.replaceState(null, '', '/device?code=XKTX-ZLCW')
  vi.stubGlobal(
    'fetch',
    vi.fn((_url: string, init?: RequestInit) => {
      const [status, body] = init?.method === 'POST' ? decided : shown
      return Promise.resolve(new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } }))
    }),
  )
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  render(
    <QueryClientProvider client={client}>
      <DevicePage />
    </QueryClientProvider>,
  )
}

const waiting = { state: 'pending', client: 'visualci CLI on ada-laptop', expires_in: 240 }

describe('DevicePage', () => {
  afterEach(() => {
    cleanup()
    vi.unstubAllGlobals()
    vi.useRealTimers()
  })

  it('says when a waiting code expires', async () => {
    open([200, waiting])
    expect(await screen.findByText(/Expires in 4 min/)).toBeTruthy()
  })

  it('says a code that expired while the page was open has expired, with no raw error', async () => {
    open([200, waiting], [409, { error: 'expired', message: 'This code has expired' }])
    fireEvent.click(await screen.findByRole('button', { name: 'Approve' }))
    expect(await screen.findByText('This code has expired.')).toBeTruthy()
    expect(screen.getByText('visualci login').className).toBe('mono')
    expect(screen.queryByRole('button', { name: 'Approve' })).toBeNull()
  })

  it('says a code approved elsewhere is already approved', async () => {
    open([200, waiting], [409, { error: 'approved', message: 'This sign-in was already approved' }])
    fireEvent.click(await screen.findByRole('button', { name: 'Approve' }))
    expect(await screen.findByText('Already approved.')).toBeTruthy()
    expect(screen.getByText('You can go back to the terminal.')).toBeTruthy()
  })

  it('treats a 404 from approving as expired', async () => {
    open([200, waiting], [404, { error: 'Not Found' }])
    fireEvent.click(await screen.findByRole('button', { name: 'Approve' }))
    expect(await screen.findByText('This code has expired.')).toBeTruthy()
    expect(screen.queryByText('Not Found')).toBeNull()
  })

  it('opens on a code already approved or expired with that state', async () => {
    open([200, { state: 'approved' }])
    expect(await screen.findByText('Already approved.')).toBeTruthy()
  })

  it('switches to expired when the time runs out, without a click', async () => {
    // The clock also moves with real time (findByText waits on it), so under load the count may already have dropped:
    // any number of seconds left will do, and 30 leaves room for a slow render before the jump past the deadline
    vi.useFakeTimers({ shouldAdvanceTime: true })
    open([200, { ...waiting, expires_in: 30 }])
    expect(await screen.findByText(/Expires in \d+ s/)).toBeTruthy()
    await act(async () => {
      vi.advanceTimersByTime(31_000)
    })
    expect(screen.getByText('This code has expired.')).toBeTruthy()
  })

  it('counts minutes, then seconds', () => {
    expect(expiresIn(600)).toBe('Expires in 10 min')
    expect(expiresIn(61)).toBe('Expires in 2 min')
    expect(expiresIn(59)).toBe('Expires in 59 s')
  })
})
