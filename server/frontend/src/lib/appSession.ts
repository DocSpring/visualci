import { useEffect, useState } from 'react'
import { appUrl } from './hosts'

/** What app.visualci.com says about this browser (`GET /auth/session`), for the site's "Open app" button. */
export type AppSession = { signed_in: boolean; name?: string; avatar_url?: string | null; org?: string | null }

let pending: Promise<AppSession | null> | null = null

/** One request per page, shared by every button. Null on any failure, a timeout included: the page keeps "Sign in". */
function fetchAppSession(): Promise<AppSession | null> {
  pending ??= fetch(appUrl('/auth/session'), { credentials: 'include', signal: AbortSignal.timeout(3000) })
    .then((r) => (r.ok ? (r.json() as Promise<AppSession>) : null))
    .catch(() => null)
  return pending
}

/** The session once it's known, after hydration; null before that, so the prerendered "Sign in" hydrates as it is. */
export function useAppSession(): AppSession | null {
  const [session, setSession] = useState<AppSession | null>(null)
  useEffect(() => {
    let live = true
    void fetchAppSession().then((s) => live && setSession(s))
    return () => {
      live = false
    }
  }, [])
  return session
}

/** Where "Open app" goes: the one organization, else the app's home. */
export const openAppHref = (s: AppSession) => appUrl(s.org ? `/${s.org}` : '/')
