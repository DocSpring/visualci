// What the screenshot lists (pages.mjs and its pages-<area>.mjs) share: the seeded people, the variants, and the reads
// and helpers more than one area's shots use.

// NOW is after the seeded data in app/src/domain/demo.rs (screenshots_seed), and EMAIL is its SCREENSHOTS_EMAIL.
export const NOW = '2026-11-20T15:00:00Z'
export const EMAIL = 'ada@example.com'

/** Grace, a member of Acme through GitHub (not an admin): the read-only views. */
export const MEMBER_EMAIL = 'grace@example.com'

/** Katherine, new: her own organization has the GitHub App and no project yet (app/src/domain/demo/newcomer.rs). */
export const NEWCOMER_EMAIL = 'katherine@example.com'

/** Hedy, the admin of an organization for each state of the two monthly quotas (app/src/domain/demo/quotas.rs). */
export const QUOTAS_EMAIL = 'hedy@example.com'

/** The changelog's screenshot shows only the days up to this one, so a pull request's new entry doesn't change it (each
 * one changed all four shots, and again after every rebase). CI refuses a new entry dated before yesterday, so no pull
 * request adds one here; changelog.test.ts checks that the newest entry renders. */
export const CHANGELOG_UNTIL = '2026-12-06'

/** A `patch` key for the page's own read, wherever its path has an id the list can't name (a snapshot's): `readOf`. */
export const PAGE_READ = '$page'

/** The read a `patch` key names on the page at `path`: PAGE_READ is the page's own (`/<org>/<project>/<rest>` reads
 * `/api/ui/orgs/<org>/projects/<project>/<rest>`), and any other key is a read's path. */
export function readOf(key, path) {
  if (key !== PAGE_READ) return key
  const [org, project, ...rest] = path.split(/[?#]/)[0].split('/').filter(Boolean)
  return ['/api/ui/orgs', org, 'projects', project, ...rest].join('/')
}

/** Who a page is taken as: `true` is Ada (EMAIL), an email address someone else from the seed. */
export const signInEmail = (signedIn) => (signedIn === true ? EMAIL : signedIn)

// Every page at both widths and both themes. The docs share one layout, so only the docs home (with the sidebar) is
// taken, to catch a CSS regression across the docs: every page of them was CI minutes for nothing (Nathan, 2 Dec 2026).
export const ALL = ['1440-light', '1440-dark', '390-light', '390-dark']

/** A wide screen only, in both themes: a tooltip opened by hovering, which a phone has no mouse for. */
export const WIDE = ['1440-light', '1440-dark']

/** Acme's web project, whose builds most of the app's shots show. */
export const WEB = '/api/ui/orgs/acme/projects/web'

/** The address of the snapshot so named in a build, found by its name. */
export const snapshot = (project, number, name, org = 'acme') => async (api) => {
  const data = await api(`/api/ui/orgs/${org}/projects/${project}/builds/${number}`)
  const row = data.snapshots.find((s) => s.name === name)
  if (!row) throw new Error(`no snapshot ${name} in ${project} build ${number}`)
  return `/${org}/${project}/builds/${number}/snapshots/${row.id}`
}
