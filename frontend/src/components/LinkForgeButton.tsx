import { useState, type ReactNode } from 'react'
import { errorMessage, post } from '../api/client'
import { Button } from './ui'

/**
 * Link another forge account to the signed-in user. The link starts with a JSON POST, which a page on another site
 * can't make with the session cookie, then goes to the forge; only a link started this way can add an identity to an
 * account (a plain sign-in link never does).
 */
export function LinkForgeButton({ forge, returnTo, children }: { forge: string; returnTo: string; children: ReactNode }) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  return (
    <>
      <Button
        size="sm"
        variant="secondary"
        loading={busy}
        onClick={async () => {
          setBusy(true)
          setError(null)
          try {
            const { url } = await post<{ url: string }>(`/auth/${encodeURIComponent(forge)}/link`, { return_to: returnTo })
            window.location.assign(url)
          } catch (e) {
            setError(errorMessage(e))
            setBusy(false)
          }
        }}
      >
        {children}
      </Button>
      {error && <span className="field-error">{error}</span>}
    </>
  )
}
