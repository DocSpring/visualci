import { Outlet, createRootRouteWithContext, createRoute, createRouter } from '@tanstack/react-router'
import { parseSearch, stringifySearch } from './search'
import type { QueryClient } from '@tanstack/react-query'
import type { SetupStepKey } from './api/types'
import { AppGate, NotFound } from './components/AppShell'
import { Home } from './pages/Home'
import { OrgPage } from './pages/OrgPage'
import type { CigenSearch } from './pages/CigenPage'
import { Suspense, lazy } from 'react'
import { RepositoriesPage } from './pages/RepositoriesPage'
import { BillingPage } from './pages/BillingPage'
import { SettingsPage } from './pages/SettingsPage'
import { ProjectPage, type ProjectTab } from './pages/ProjectPage'
import { PullPage } from './pages/PullPage'
import { HistoryPage } from './pages/HistoryPage'
import { buildRoutes } from './buildRoutes'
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
const CigenPage = lazy(() => import('./pages/CigenPage').then((m) => ({ default: m.CigenPage })))
// cigen's pass store, loaded when it's opened (few people have passes, and the app's script has a budget): a repository opened (`repository`, its passes narrowed to `job`) and a key asked about (`why`)
const cigenRoute = createRoute({
  getParentRoute: () => appRoute,
  path: 'account/cigen',
  component: () => (
    <Suspense fallback={null}>
      <CigenPage />
    </Suspense>
  ),
  validateSearch: (search: Record<string, unknown>): CigenSearch => {
    const text = (v: unknown) => (typeof v === 'string' || typeof v === 'number') && String(v).length <= 300 ? String(v) : undefined
    const repository = text(search.repository)
    return {
      ...(repository && /^\d{1,20}$/.test(repository) ? { repository } : {}),
      ...(text(search.job) ? { job: text(search.job) } : {}),
      ...(text(search.why) ? { why: text(search.why) } : {}),
    }
  },
})
// `device` is a reserved slug: `visualci login` sends people here to approve the CLI's code.
const deviceRoute = createRoute({ getParentRoute: () => appRoute, path: 'device', component: DevicePage })

const SETUP_STEPS = ['install_github_app', 'add_gitlab_project', 'add_forgejo_project', 'connect_agent', 'add_to_ci', 'review_changes'] as const
const orgRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org',
  component: OrgPage,
  // The GitHub App's Setup URL lands here with the next step open and the installation it set up; Settings' "Create a
  // project by hand" with the form open (`create`)
  validateSearch: (search: Record<string, unknown>): { setup?: SetupStepKey; installation?: string; create?: true } => ({
    ...(SETUP_STEPS.includes(search.setup as SetupStepKey) ? { setup: search.setup as SetupStepKey } : {}),
    ...(search.create ? { create: true as const } : {}),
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
  ): { installation?: string; q?: string; page?: number; source?: 'gitlab' | 'forgejo'; waiting?: string } => ({
    ...(search.source === 'gitlab' || search.source === 'forgejo' ? { source: search.source } : {}),
    ...(typeof search.waiting === 'string' && /^[a-z0-9-]{1,60}$/.test(search.waiting) ? { waiting: search.waiting } : {}),
    ...(search.installation != null && /^\d{1,20}$/.test(String(search.installation)) ? { installation: String(search.installation) } : {}),
    ...(typeof search.q === 'string' && search.q !== '' ? { q: search.q.slice(0, 100) } : {}),
    ...(Number(search.page) > 1 ? { page: Math.floor(Number(search.page)) } : {}),
  }),
})

// Every member reads the organization's settings; its admins change them
const settingsRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org/settings',
  component: SettingsPage,
  // `gitlab`: a GitLab's address to add, from Add a GitLab project (a project URL on a GitLab the organization lacks)
  validateSearch: (search: Record<string, unknown>): { gitlab?: string } =>
    typeof search.gitlab === 'string' && search.gitlab ? { gitlab: search.gitlab } : {},
})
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
  // `hook`: how the one-click Forgejo webhook setup went, coming back from it (`auth::forgejo_hooks`)
  validateSearch: (search: Record<string, unknown>): { tab?: ProjectTab; hook?: string } => ({
    ...(search.tab === 'settings' || search.tab === 'tokens' ? { tab: search.tab } : {}),
    ...(typeof search.hook === 'string' && search.tab === 'settings' ? { hook: search.hook } : {}),
  }),
})

const [buildRoute, snapshotRoute] = buildRoutes(() => appRoute)

const pullRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org/$project/pulls/$number',
  params: {
    parse: (p) => ({ ...p, number: Number(p.number) }),
    stringify: (p) => ({ ...p, number: String(p.number) }),
  },
  component: PullPage,
})

// A snapshot's history (sc-12364): the hosted app's only, since `visualci review` serves one build
const historyRoute = createRoute({
  getParentRoute: () => appRoute,
  path: '$org/$project/builds/$number/snapshots/$id/history',
  params: {
    parse: (p) => ({ ...p, number: Number(p.number) }),
    stringify: (p) => ({ ...p, number: String(p.number) }),
  },
  component: HistoryPage,
})

const routeTree = rootRoute.addChildren([
  homeRoute,
  appRoute.addChildren([accountRoute, askRoute, cigenRoute, deviceRoute, staffRoute, staffFeedbackRoute, staffEmailsRoute, orgRoute, repositoriesRoute, settingsRoute, billingRoute, billingUsageRoute, billingMethodsRoute, billingInvoicesRoute, projectRoute, buildRoute, pullRoute, snapshotRoute, historyRoute]),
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
