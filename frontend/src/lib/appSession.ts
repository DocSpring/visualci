import { useEffect, useState } from 'react'
import { appUrl } from './hosts'

/** What app.visualci.com says about this browser (`GET /auth/session`), for the site's "Open app" button. */
export type AppSession = { signed_in: boolean; name?: string; avatar_url?: string | null; org?: string | null }

let pending: Promise<AppSession | null> | null = null

/** The class the page's head script sets from the app's `vci_signed_in` hint cookie, before the first paint. CSS shows
 * "Open app" or "Sign in" by it (`.site-auth-in`, `.site-auth-out`) until the session is known. */
export const SIGNED_IN_CLASS = 'vci-signed-in'

/** Make the page and the hint agree with what the app said. The app renews or clears the cookie itself; clearing it
 * here too covers a response the browser didn't store. */
function applyHint(session: AppSession | null) {
  if (!session || typeof document === 'undefined') return
  document.documentElement.classList.toggle(SIGNED_IN_CLASS, session.signed_in)
  if (!session.signed_in) {
    for (const domain of ['', `; Domain=${location.hostname}`]) {
      document.cookie = `vci_signed_in=; Max-Age=0; Path=/${domain}`
    }
  }
}

/** One request per page, shared by every button. Null on any failure, a timeout included: the page keeps what the
 * hint showed. */
function fetchAppSession(): Promise<AppSession | null> {
  pending ??= fetch(appUrl('/auth/session'), { credentials: 'include', signal: AbortSignal.timeout(3000) })
    .then((r) => (r.ok ? (r.json() as Promise<AppSession>) : null))
    .catch(() => null)
    .then((s) => {
      applyHint(s)
      return s
    })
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
