// The pages VisualCI's own screenshots cover, shared by capture.mjs (which takes them) and checks.mjs (which checks
// every one of them for sideways scrolling on a phone).

// Matches NOW and EMAIL in server/src/tasks/screenshots_seed.rs.
export const NOW = '2026-11-20T15:00:00Z'
export const EMAIL = 'ada@example.com'

const DOCS = [
  'index', 'quick-start', 'agents', 'pdfs', 'screenshots', 'support',
  'ci/github-actions', 'ci/circleci', 'ci/buildkite', 'ci/gitlab', 'ci/other',
  'snapshots/jest', 'snapshots/vitest', 'snapshots/insta', 'snapshots/syrupy', 'snapshots/rspec-snapshot',
  'reference/cli', 'reference/api', 'reference/credits',
]

// Every page at both widths and both themes, except the docs: they share one layout, so each docs page is taken at
// 1440 light and 390 dark, which still covers both widths and both themes.
const ALL = ['1440-light', '1440-dark', '390-light', '390-dark']
const DOCS_VARIANTS = ['1440-light', '390-dark']

/** The pages: [name, path or async (api) => path, signed in?, variants]. */
export function pages() {
  const snapshot = (project, number, name) => async (api) => {
    const data = await api(`/api/ui/orgs/acme/projects/${project}/builds/${number}`)
    const row = data.snapshots.find((s) => s.name === name)
    if (!row) throw new Error(`no snapshot ${name} in ${project} build ${number}`)
    return `/acme/${project}/builds/${number}/snapshots/${row.id}`
  }
  return [
    ['landing', '/', false, ALL],
    ...DOCS.map((slug) => [`docs/${slug}`, slug === 'index' ? '/docs/' : `/docs/${slug}/`, false, DOCS_VARIANTS]),
    ['app/orgs', '/', true, ALL],
    ['app/org', '/acme', true, ALL],
    ['app/project/builds', '/acme/web', true, ALL],
    ['app/project/settings', '/acme/web?tab=settings', true, ALL],
    ['app/project/tokens', '/acme/web?tab=tokens', true, ALL],
    ['app/build/changes', '/acme/web/builds/3', true, ALL],
    ['app/build/approved', '/acme/web/builds/4', true, ALL],
    ['app/build/failed', '/acme/invoices/builds/2', true, ALL],
    ['app/snapshot/image', snapshot('web', 3, 'dashboard/1440-light'), true, ALL],
    ['app/snapshot/pdf', snapshot('web', 3, 'receipt.pdf'), true, ALL],
    ['app/snapshot/json', snapshot('web', 3, 'api/orders.json'), true, ALL],
    ['app/snapshot/html', snapshot('web', 3, 'emails/welcome.html'), true, ALL],
    ['app/snapshot/text', snapshot('web', 3, 'cli/help.txt'), true, ALL],
    ['app/billing/team', '/acme/billing', true, ALL],
    ['app/billing/free', '/side-project/billing', true, ALL],
    ['app/account', '/account', true, ALL],
  ]
}
