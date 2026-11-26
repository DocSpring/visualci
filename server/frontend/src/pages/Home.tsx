import { useMe } from '../api/hooks'
import { AppShell } from '../components/AppShell'
import { Spinner } from '../components/ui'
import { Landing } from './Landing'
import { OrgsPage } from './OrgsPage'

/** `/` is the landing page when signed out and the list of organizations when signed in. */
export function Home() {
  const me = useMe()
  if (me.isPending) {
    return (
      <div className="splash">
        <Spinner />
      </div>
    )
  }
  if (!me.data) return <Landing />
  return (
    <AppShell>
      <OrgsPage />
    </AppShell>
  )
}
