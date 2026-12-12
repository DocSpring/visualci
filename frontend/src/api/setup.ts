import type { Org, Setup } from './types'

/**
 * The setup checklist as the page reads it: an answer without `github` (the installations set up for the organization)
 * reads as none set up, and is reported to Sentry as a warning, instead of the organization page going blank. On 7
 * Dec 2026 a browser got an org answer without it from somewhere other than VisualCI's servers (Sentry
 * VISUALCI-PROD-JS-1).
 */
export function checkedSetup(setup: Setup, org: string): Setup {
  if (Array.isArray(setup.github)) return setup
  // Sentry loaded when it reports: this module is in the API hooks the landing page and the docs load, which don't
  // report errors (sc-12734)
  const keys = Object.keys(setup ?? {})
  void import('@sentry/react').then((Sentry) =>
    Sentry.captureMessage('setup.github missing from an organization answer', { level: 'warning', tags: { org }, extra: { keys } }),
  )
  return { ...setup, github: [] }
}

/** An organization answer with its setup checklist checked ([`checkedSetup`]). */
export function checkedOrg(o: Org): Org {
  return o.setup ? { ...o, setup: checkedSetup(o.setup, o.slug) } : o
}
