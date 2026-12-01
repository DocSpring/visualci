import { Navigate, getRouteApi } from '@tanstack/react-router'
import { useMe } from '../api/hooks'
import { AppShell } from '../components/AppShell'
import { Spinner } from '../components/ui'
import { Landing } from './Landing'
import { OrgsPage } from './OrgsPage'

const route = getRouteApi('/')

/**
 * `/` is the landing page when signed out. Signed in with one organization, it goes straight to that organization
 * (where setup starts), replacing this entry so Back doesn't bounce; with several, or `?all=1`, it lists them.
 */
export function Home() {
  const me = useMe()
  const { all } = route.useSearch()
  if (me.isPending) {
    return (
      <div className="splash">
        <Spinner />
      </div>
    )
  }
  if (!me.data) return <Landing />
  if (me.data.organizations.length === 1 && !all) {
    return <Navigate to="/$org" params={{ org: me.data.organizations[0].slug }} replace />
  }
  return (
    <AppShell>
      <OrgsPage />
    </AppShell>
  )
}
