// The local build's routes: the app's own build and snapshot routes, with the same ids (the pages read their params
// through getRouteApi('/_app/…')), under a shell of its own. Every other address goes to the one build.
import { Outlet, createHashHistory, createRootRouteWithContext, createRoute, createRouter } from '@tanstack/react-router'
import type { QueryClient } from '@tanstack/react-query'
import { parseSearch, stringifySearch } from '../search'
import { buildRoutes } from '../buildRoutes'
import { REPORT } from '../lib/local'
import { LocalShell, ToBuild } from './LocalShell'

const rootRoute = createRootRouteWithContext<{ queryClient: QueryClient }>()({
  component: Outlet,
  notFoundComponent: ToBuild,
})
const appRoute = createRoute({ getParentRoute: () => rootRoute, id: '_app', component: LocalShell })
const homeRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: '/',
  component: ToBuild,
})
const [buildRoute, snapshotRoute] = buildRoutes(() => appRoute)

export function makeLocalRouter(queryClient: QueryClient) {
  return createRouter({
    routeTree: rootRoute.addChildren([homeRoute, appRoute.addChildren([buildRoute, snapshotRoute])]),
    // A report opens from a file: its addresses live in the fragment
    ...(REPORT ? { history: createHashHistory() } : {}),
    context: { queryClient },
    scrollRestoration: true,
    parseSearch,
    stringifySearch,
  })
}
