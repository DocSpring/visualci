import { Outlet, createRootRouteWithContext, createRoute, createRouter } from '@tanstack/react-router'
import { parseSearch, stringifySearch } from './search'
import type { QueryClient } from '@tanstack/react-query'
import type { SetupStepKey } from './api/types'
import { AppGate, NotFound } from './components/AppShell'
import { Home } from './pages/Home'
import { OrgPage } from './pages/OrgPage'
import { RepositoriesPage } from './pages/RepositoriesPage'
import { BillingPage } from './pages/BillingPage'
import { SettingsPage } from './pages/SettingsPage'
import { ProjectPage, type ProjectTab } from './pages/ProjectPage'
import { BuildPage } from './pages/BuildPage'
import { PullPage } from './pages/PullPage'
import { SnapshotPage } from './pages/SnapshotPage'
import { SNAPSHOT_MODES, type SnapshotMode } from './lib/snapshotModes'
import { AccountPage } from './pages/AccountPage'
import { StaffFeedbackPage } from './pages/StaffFeedbackPage'
import { StaffEmailsPage } from './pages/StaffEmailsPage'
import { StaffPage } from './pages/StaffPage'
import { AskPage } from './pages/AskPage'
import { DevicePage } from './pages/DevicePage'

const rootRoute = createRootRouteWithContext<{ queryClient: QueryClient }>()({
  component: Outlet,
  notFoundComponent: NotFound,
})

const homeRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/',
  component: Home,
  // `?all=1` lists the organizations even when there's one (otherwise `/` goes straight to it).
  validateSearch: (search: Record<string, unknown>): { all?: boolean } => (search.all ? { all: true } : {}),
})

// An MCP client's sign-in and consent: outside the app's layout, since the person may not have an account yet.

// Every signed-in screen below `/` sits in this pathless layout: the top bar, and a sign-in prompt for deep links
// opened while signed out.
const appRoute = createRoute({ getParentRoute: () => rootRoute, id: '_app', component: AppGate })

// `account` is a reserved organization slug, so this static route never hides an organization.
const accountRoute = createRoute({ getParentRoute: () => appRoute, path: 'account', component: AccountPage })

// `staff` is reserved too. The API answers 404 to anyone who isn't staff.
const staffFeedbackRoute = createRoute({ getParentRoute: () => appRoute, path: 'staff/feedback', component: StaffFeedbackPage })
const staffEmailsRoute = createRoute({ getParentRoute: () => appRoute, path: 'staff/emails', component: StaffEmailsPage })
const staffRoute = createRoute({ getParentRoute: () => appRoute, path: 'staff', component: StaffPage })
const askRoute = createRoute({ getParentRoute: () => appRoute, path: 'account/ask', component: AskPage })
// `device` is a reserved slug: `visualci login` sends people here to approve the CLI's code.
const deviceRoute = createRoute({ getParentRoute: () => appRoute, path: 'device', component: DevicePage })

const SETUP_STEPS = ['install_github_app', 'connect_agent', 'add_to_ci', 'review_changes'] as const
const orgRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org',
  component: OrgPage,
  // The GitHub App's Setup URL lands here with the next step open and the installation it set up
  validateSearch: (search: Record<string, unknown>): { setup?: SetupStepKey; installation?: string } => ({
    ...(SETUP_STEPS.includes(search.setup as SetupStepKey) ? { setup: search.setup as SetupStepKey } : {}),
    ...(search.installation != null && /^\d{1,20}$/.test(String(search.installation)) ? { installation: String(search.installation) } : {}),
  }),
})

// The repository picker: the GitHub App's set-up lands here, and "Add repositories" opens it later
const repositoriesRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org/repositories',
  component: RepositoriesPage,
  validateSearch: (
    search: Record<string, unknown>,
  ): { installation?: string; q?: string; page?: number; source?: 'gitlab'; waiting?: string } => ({
    ...(search.source === 'gitlab' ? { source: 'gitlab' as const } : {}),
    ...(typeof search.waiting === 'string' && /^[a-z0-9-]{1,60}$/.test(search.waiting) ? { waiting: search.waiting } : {}),
    ...(search.installation != null && /^\d{1,20}$/.test(String(search.installation)) ? { installation: String(search.installation) } : {}),
    ...(typeof search.q === 'string' && search.q !== '' ? { q: search.q.slice(0, 100) } : {}),
    ...(Number(search.page) > 1 ? { page: Math.floor(Number(search.page)) } : {}),
  }),
})

// Every member reads the organization's settings; its admins change them
const settingsRoute = createRoute({ getParentRoute: () => appRoute, path: '$org/settings', component: SettingsPage })
const billingRoute = createRoute({ getParentRoute: () => appRoute, path: '$org/billing', component: () => <BillingPage tab="plan" /> })
const billingUsageRoute = createRoute({ getParentRoute: () => appRoute, path: '$org/billing/usage', component: () => <BillingPage tab="usage" /> })
const billingMethodsRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org/billing/payment-methods',
  component: () => <BillingPage tab="payment-methods" />,
})
const billingInvoicesRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org/billing/invoices',
  component: () => <BillingPage tab="invoices" />,
})

const projectRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org/$project',
  component: ProjectPage,
  validateSearch: (search: Record<string, unknown>): { tab?: ProjectTab } =>
    search.tab === 'settings' || search.tab === 'tokens' ? { tab: search.tab } : {},
})

const buildRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org/$project/builds/$number',
  params: {
    parse: (p) => ({ ...p, number: Number(p.number) }),
    stringify: (p) => ({ ...p, number: String(p.number) }),
  },
  component: BuildPage,
})

const pullRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org/$project/pulls/$number',
  params: {
    parse: (p) => ({ ...p, number: Number(p.number) }),
    stringify: (p) => ({ ...p, number: String(p.number) }),
  },
  component: PullPage,
})

const snapshotRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org/$project/builds/$number/snapshots/$id',
  params: {
    parse: (p) => ({ ...p, number: Number(p.number) }),
    stringify: (p) => ({ ...p, number: String(p.number) }),
  },
  // ?mode=side|diff|slider|base|head opens the snapshot in that view (and remembers it, like the buttons).
  // ?against=previous compares with the branch's previous build instead of the baseline; ?thread=<id> selects a
  // comment thread.
  validateSearch: (
    search: Record<string, unknown>,
  ): { mode?: SnapshotMode; against?: 'previous'; thread?: string } => ({
    ...(typeof search.mode === 'string' && (SNAPSHOT_MODES as readonly string[]).includes(search.mode)
      ? { mode: search.mode as SnapshotMode }
      : {}),
    ...(search.against === 'previous' ? { against: 'previous' as const } : {}),
    ...(typeof search.thread === 'string' || typeof search.thread === 'number' ? { thread: String(search.thread) } : {}),
  }),
  component: SnapshotPage,
})

const routeTree = rootRoute.addChildren([
  homeRoute,
  appRoute.addChildren([accountRoute, askRoute, deviceRoute, staffRoute, staffFeedbackRoute, staffEmailsRoute, orgRoute, repositoriesRoute, settingsRoute, billingRoute, billingUsageRoute, billingMethodsRoute, billingInvoicesRoute, projectRoute, buildRoute, pullRoute, snapshotRoute]),
])

export function makeRouter(queryClient: QueryClient) {
  return createRouter({
    routeTree,
    context: { queryClient },
    scrollRestoration: true,
    defaultPreload: 'intent',
    defaultPreloadStaleTime: 0,
    parseSearch,
    stringifySearch,
  })
}

declare module '@tanstack/react-router' {
  interface Register {
    router: ReturnType<typeof makeRouter>
  }
}
