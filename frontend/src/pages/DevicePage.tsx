import { useState } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'
import { ApiError, errorMessage, get, post } from '../api/client'
import { Button } from '../components/ui'

/** Where `visualci login` sends people: confirm the code the CLI shows, then approve or deny it. */
export function DevicePage() {
  const fromLink = new URLSearchParams(window.location.search).get('code') ?? ''
  const [typed, setTyped] = useState(fromLink)
  const [code, setCode] = useState(fromLink)
  const pending = useQuery({
    queryKey: ['device', code],
    queryFn: () => get<{ client: string }>(`/api/ui/device/${encodeURIComponent(code)}`),
    enabled: code.length > 0,
    retry: false,
  })
  const decide = useMutation({
    mutationFn: (approve: boolean) => post(`/api/ui/device/${encodeURIComponent(code)}`, { approve }),
  })

  return (
    <div className="page page-narrow">
      <div className="page-head">
        <h1>Sign in the CLI</h1>
      </div>
      {decide.isSuccess ? (
        <section className="panel" role="status">
          <h2>{decide.variables ? 'Signed in.' : 'Denied.'}</h2>
          <p className="muted">{decide.variables ? 'You can go back to the terminal.' : 'The CLI wasn’t signed in.'}</p>
        </section>
      ) : pending.data ? (
        <section className="panel">
          <p>
            <strong>{pending.data.client}</strong> wants to sign in as you, with code{' '}
            <span className="mono">{code}</span>.
          </p>
          <p className="muted">Approve only if you started it and the terminal shows the same code.</p>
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
                ? 'No sign-in is waiting for that code. It may have expired: run visualci login again.'
                : errorMessage(pending.error)}
            </p>
          )}
        </form>
      )}
    </div>
  )
}
