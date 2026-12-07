import * as Sentry from '@sentry/react'

// Browser errors in the app go to Sentry's visualci-prod-js project, so a crash someone hits while signing up or
// setting up a project reaches the team the way the server's errors do. Only production builds report
// (VISUALCI_ANALYTICS=1, as for Plausible), and only on the production app's host, so dev servers, previews and CI's
// screenshot builds send nothing. Nothing personal goes: no IP address, cookies, request bodies or user, and no
// session replay or tracing. The source maps ship with the app (the repository is public), and Sentry reads them from
// there by each bundle's hashed name, so events need no release (a commit in the build would rebuild the frontend's
// Docker layer on every commit).

/** The project's client key: public by design, it only lets a browser send events. */
const DSN = 'https://76d3cb81773385fb2589e9513be22ea4@o97821.ingest.us.sentry.io/4512557412319232'

/** Whether this page reports its errors: a production build, on the production app's host. */
export function reporting(enabled: boolean, host: string, appUrl: string): boolean {
  try {
    return enabled && host === new URL(appUrl).host
  } catch {
    return false
  }
}

/** Start reporting this page's errors, when it should. */
export function startErrorReporting(): void {
  if (!reporting(__VISUALCI_SENTRY__, window.location.host, __VISUALCI_HOSTS__.app)) return
  Sentry.init({
    dsn: DSN,
    environment: 'production',
    sendDefaultPii: false,
    tracesSampleRate: 0,
  })
}

/** React's root error callbacks: errors an error boundary caught, errors none did, and errors React recovered from. */
export const rootErrorHandlers = {
  onCaughtError: Sentry.reactErrorHandler(),
  onUncaughtError: Sentry.reactErrorHandler(),
  onRecoverableError: Sentry.reactErrorHandler(),
}
