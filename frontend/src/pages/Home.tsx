import { Navigate, getRouteApi } from '@tanstack/react-router'
import { Suspense, lazy, useEffect } from 'react'
import { useMe } from '../api/hooks'
import { AppShell } from '../components/AppShell'
import { Spinner } from '../components/ui'
import { leaveFor, onAppHost, siteUrl } from '../lib/hosts'
import { OrgsPage } from './OrgsPage'

const route = getRouteApi('/')
// Only a signed-out `/` on a single-origin server shows it (the site has its own page), so the app's pages don't load it
const Landing = lazy(() => import('./Landing').then((m) => ({ default: m.Landing })))

/**
 * `/` is the landing page when signed out, on the site's host or a single-origin server (never on the app's own host).
 * Signed in with one organization, it goes straight to that organization (where setup starts), replacing this entry so
 * Back doesn't bounce; with several, or `?all=1`, it lists them.
 */
export function Home() {
  const me = useMe()
  const { all } = route.useSearch()
  // Signed out on the app's own host: the site. The landing page shows only on the site (and on a single-origin dev
  // server or self-hosted install); the server sends a signed-out `/` there too, so this is only for a session that
  // ended while the page was open.
  const leave = !me.isPending && !me.data && onAppHost()
  useEffect(() => {
    if (leave) leaveFor(siteUrl('/'))
  }, [leave])
  if (me.isPending || leave) {
    return (
      <div className="splash">
        <Spinner />
      </div>
    )
  }
  if (!me.data) {
    return (
      <Suspense fallback={<div className="splash"><Spinner /></div>}>
        <Landing />
      </Suspense>
    )
  }
  if (me.data.organizations.length === 1 && !all) {
    return <Navigate to="/$org" params={{ org: me.data.organizations[0].slug }} replace />
  }
  return (
    <AppShell>
      <OrgsPage />
    </AppShell>
  )
}
