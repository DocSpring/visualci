import { type ReactNode, useEffect, useState } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'
import { ApiError, errorMessage, get, post } from '../api/client'
import { Button } from '../components/ui'

/** Where a code's sign-in stands; `pending` is the only one that can be approved or denied. */
type DeviceState = 'pending' | 'approved' | 'denied' | 'expired'
type Pending = { state: DeviceState; client?: string; expires_in?: number }
/** How a sign-in ended, from this page or before it: what the page says instead of the buttons. */
type Ended = Exclude<DeviceState, 'pending'> | 'signed_in' | 'refused'

/** Where `visualci login` sends people: confirm the code the CLI shows, then approve or deny it. */
export function DevicePage() {
  const fromLink = new URLSearchParams(window.location.search).get('code') ?? ''
  const [typed, setTyped] = useState(fromLink)
  const [code, setCode] = useState(fromLink)
  const pending = useQuery({
    queryKey: ['device', code],
    queryFn: async () => {
      const p = await get<Pending>(`/api/ui/device/${encodeURIComponent(code)}`)
      return { ...p, deadline: p.expires_in === undefined ? null : Date.now() + p.expires_in * 1000 }
    },
    enabled: code.length > 0,
    retry: false,
    staleTime: Infinity,
  })
  const decide = useMutation({
    mutationFn: (approve: boolean) => post(`/api/ui/device/${encodeURIComponent(code)}`, { approve }),
  })
  const left = useSecondsLeft(pending.data?.deadline ?? null, pending.data?.expires_in)

  const ended = endedState(pending.data?.state, left, decide.isSuccess ? decide.variables : null, decide.error)

  return (
    <div className="page page-narrow">
      <div className="page-head">
        <h1>Sign in the CLI</h1>
      </div>
      {ended ? (
        <DeviceEnded state={ended} />
      ) : pending.data ? (
        <section className="panel">
          <p>
            <strong>{pending.data.client}</strong> wants to sign in as you, with code{' '}
            <span className="mono">{code}</span>.
          </p>
          <p className="muted">
            Approve only if you started it and the terminal shows the same code.
            {left !== null && <> {expiresIn(left)}.</>}
          </p>
          {decide.isError && <p className="field-error">{errorMessage(decide.error)}</p>}
          <div className="device-actions">
            <Button variant="ghost" disabled={decide.isPending} onClick={() => decide.mutate(false)}>
              Deny
            </Button>
            <Button variant="primary" loading={decide.isPending} onClick={() => decide.mutate(true)}>
              Approve
            </Button>
          </div>
        </section>
      ) : (
        <form
          className="panel"
          onSubmit={(e) => {
            e.preventDefault()
            setCode(typed.trim())
          }}
        >
          <label htmlFor="device-code">The code the terminal shows</label>
          <div className="input-row">
            <input
              id="device-code"
              className="input mono"
              placeholder="ABCD-EFGH"
              autoComplete="off"
              value={typed}
              onChange={(e) => setTyped(e.target.value)}
            />
            <Button type="submit" variant="primary" loading={pending.isFetching}>
              Continue
            </Button>
          </div>
          {pending.isError && (
            <p className="field-error">
              {pending.error instanceof ApiError && pending.error.status === 404
                ? 'No sign-in is waiting for that code. Check it against the terminal, or run visualci login again.'
                : errorMessage(pending.error)}
            </p>
          )}
        </form>
      )}
    </div>
  )
}

/**
 * How the sign-in ended, if it has: decided here (`signed_in`, `refused`), refused by the server because it no longer
 * waits (409 with why, or 404: expired), found that way on opening, or out of time while the page was open.
 */
export function endedState(
  state: DeviceState | undefined,
  left: number | null,
  decided: boolean | null,
  error: Error | null,
): Ended | null {
  if (decided !== null) return decided ? 'signed_in' : 'refused'
  if (error instanceof ApiError && (error.status === 404 || error.status === 409)) {
    return error.code === 'approved' || error.code === 'denied' ? error.code : 'expired'
  }
  if (state && state !== 'pending') return state
  if (left !== null && left <= 0) return 'expired'
  return null
}

const AGAIN = (
  <>
    Run <span className="mono">visualci login</span> again
  </>
)

const ENDED: Record<Ended, [string, ReactNode]> = {
  signed_in: ['Signed in.', 'You can go back to the terminal.'],
  refused: ['Denied.', 'The CLI wasn’t signed in.'],
  approved: ['Already approved.', 'You can go back to the terminal.'],
  denied: ['Already denied.', <>The CLI wasn’t signed in. {AGAIN} to sign it in.</>],
  expired: ['This code has expired.', <>{AGAIN}.</>],
}

/** What the page says once a sign-in can no longer be approved or denied. */
export function DeviceEnded({ state }: { state: Ended }) {
  const [title, line] = ENDED[state]
  return (
    <section className="panel" role="status">
      <h2>{title}</h2>
      <p className="muted">{line}</p>
    </section>
  )
}

/** "Expires in 4 min", or under a minute "Expires in 40 s". */
export function expiresIn(seconds: number): string {
  return seconds >= 60 ? `Expires in ${Math.ceil(seconds / 60)} min` : `Expires in ${Math.max(seconds, 0)} s`
}

/** Seconds until `deadline` (a time in ms), ticking each second, never more than the `most` the server gave (the clock
 *  read at mount is from before the answer came); null without one. */
function useSecondsLeft(deadline: number | null, most: number | undefined): number | null {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (deadline === null) return
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [deadline])
  return deadline === null ? null : Math.min(most ?? Infinity, Math.ceil((deadline - now) / 1000))
}
