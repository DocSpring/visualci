import { useQuery } from '@tanstack/react-query'
import { Navigate, Outlet, useRouterState } from '@tanstack/react-router'
import { ApiError } from '../api/client'
import { AppLogo } from '../components/AppLogo'
import { CodeBlock, Spinner } from '../components/ui'
import { ThemeToggle } from '../components/ThemeToggle'
import { Toaster } from '../components/Toast'
import { REPORT } from '../lib/local'
import { FetchedNotice } from './FetchedNotice'
import { localInfoQuery } from './info'

/** The local build's frame: the logo, where the references live, and the theme switch. No account, organizations or
 * billing: `visualci review` serves one build to the person who ran it. */
export function LocalShell() {
  const info = useQuery(localInfoQuery)
  // The banner lines up with the build page's column; a snapshot's page is the window's width, and so is it there
  const onSnapshot = useRouterState({ select: (r) => r.location.pathname.includes('/snapshots/') })
  // Signed out, or the server gone: the gate on its own, as at any other address
  if (info.error) return <SignedOut error={info.error} />
  return (
    <div className="app">
      <header className="topbar">
        <AppLogo />
        <span className="muted">
          {REPORT ? 'Report' : 'Local'}
          {info.data ? ` · ${info.data.project}` : ''}
        </span>
        <div className="topbar-end">
          <ThemeToggle />
        </div>
      </header>
      <main className="app-main">
        {REPORT && (
          <div className={`notice report-notice${onSnapshot ? '' : ' report-notice-column'}`}>
            <p>
              A read-only report of this run. To approve its changes, run{' '}
              {info.data?.ci ? (
                <>
                  <code>visualci fetch</code>, then <code>visualci review</code>
                </>
              ) : (
                <code>visualci review</code>
              )}{' '}
              in the repository.
            </p>
          </div>
        )}
        {!REPORT && info.data?.fetched && <FetchedNotice fetched={info.data.fetched} column={!onSnapshot} />}
        <Outlet />
      </main>
      <Toaster />
    </div>
  )
}

/** Any address but a build's or a snapshot's: the one build this server has. */
export function ToBuild() {
  const info = useQuery(localInfoQuery)
  if (info.error) return <SignedOut error={info.error} />
  if (!info.data) return <Spinner />
  return <Navigate to="/$org/$project/builds/$number" params={{ org: 'local', project: info.data.project, number: 1 }} replace />
}

function SignedOut({ error }: { error: Error }) {
  const unauthorized = error instanceof ApiError && error.status === 401
  return (
    <div className="gate">
      <AppLogo />
      <h1>{unauthorized ? 'Open the link from your terminal' : 'The review server stopped'}</h1>
      <p className="muted">Run this in your repository, then open the link it prints.</p>
      <CodeBlock code="visualci review" />
    </div>
  )
}
