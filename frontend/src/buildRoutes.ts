// The build and snapshot routes, which the hosted router (router.tsx) and `visualci review`'s (local/router.tsx) both
// mount under their `_app` route, with the same ids (the pages read their params through getRouteApi('/_app/…')).
import { createRoute, type AnyRoute } from '@tanstack/react-router'
import { BuildPage } from './pages/BuildPage'
import { SnapshotPage } from './pages/SnapshotPage'
import { SNAPSHOT_MODES, type SnapshotMode } from './lib/snapshotModes'

/** A snapshot page's search: ?mode=side|diff|slider|base|head|onion opens it in that view (and remembers it, like the
 * buttons); ?against=previous compares with the branch's previous build instead of the baseline; ?thread=<id> selects
 * a comment thread. */
function snapshotSearch(search: Record<string, unknown>): { mode?: SnapshotMode; against?: 'previous'; thread?: string } {
  return {
    ...(typeof search.mode === 'string' && (SNAPSHOT_MODES as readonly string[]).includes(search.mode)
      ? { mode: search.mode as SnapshotMode }
      : {}),
    ...(search.against === 'previous' ? { against: 'previous' as const } : {}),
    ...(typeof search.thread === 'string' || typeof search.thread === 'number' ? { thread: String(search.thread) } : {}),
  }
}

/** The build route and the snapshot route under `parent`. */
export function buildRoutes<Parent extends AnyRoute>(parent: () => Parent) {
  const build = createRoute({
    getParentRoute: parent,
    path: '$org/$project/builds/$number',
    params: {
      parse: (p) => ({ ...p, number: Number(p.number) }),
      stringify: (p) => ({ ...p, number: String(p.number) }),
    },
    component: BuildPage,
  })
  const snapshot = createRoute({
    getParentRoute: parent,
    path: '$org/$project/builds/$number/snapshots/$id',
    params: {
      parse: (p) => ({ ...p, number: Number(p.number) }),
      stringify: (p) => ({ ...p, number: String(p.number) }),
    },
    validateSearch: snapshotSearch,
    component: SnapshotPage,
  })
  return [build, snapshot] as const
}
