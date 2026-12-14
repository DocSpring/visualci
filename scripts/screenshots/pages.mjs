// The pages VisualCI's own screenshots cover, shared by capture.mjs (which takes them) and checks.mjs (which checks
// every one of them for sideways scrolling on a phone).

import { cigenShots } from './cigen-shots.mjs'

// NOW is after the seeded data in app/src/domain/demo.rs (screenshots_seed), and EMAIL is its SCREENSHOTS_EMAIL.
export const NOW = '2026-11-20T15:00:00Z'
export const EMAIL = 'ada@example.com'
/** Grace, a member of Acme through GitHub (not an admin): the read-only views. */
export const MEMBER_EMAIL = 'grace@example.com'
/** Margaret, admin of Kestrel: a rerun-unstable snapshot and one whose captures never settled (demo/unstable.rs). */
const UNSTABLE_EMAIL = 'margaret@example.com'
/** Katherine, new: her own organization has the GitHub App and no project yet (app/src/domain/demo/newcomer.rs). */
const NEWCOMER_EMAIL = 'katherine@example.com'
// The screenshots' GitLab newcomer, signed in only with GitLab (demo/gitlab.rs)
const GITLAB_EMAIL = 'mary@example.com'
/** Joan, signed in only with Codeberg, admin of Nebula (demo/codeberg.rs). */
const CODEBERG_EMAIL = 'joan@example.com'
// Relay's admin: a link a sync lost on each forge (sc-11971)
const LINK_LOST_EMAIL = 'annie@example.com'
/** Evelyn, admin of Lumen: a pull request whose footer change is the same on four docs pages (demo/same_change.rs). */
const SAME_CHANGE_EMAIL = 'evelyn@example.com'
const PAGES_EMAIL = 'mae@example.com'
/** Dorothy, new and signed in only with GitLab: her own organization, no project yet (demo/gitlab.rs). */
const GITLAB_NEWCOMER_EMAIL = 'dorothy@example.com'
/** Hedy, the admin of an organization for each state of the two monthly quotas (app/src/domain/demo/quotas.rs). */
const QUOTAS_EMAIL = 'hedy@example.com'

/** The changelog's screenshot shows only the days up to this one, so a pull request's new entry doesn't change it (each
 * one changed all four shots, and again after every rebase). CI refuses a new entry dated before yesterday, so no pull
 * request adds one here; changelog.test.ts checks that the newest entry renders. */
export const CHANGELOG_UNTIL = '2026-12-06'

/** A `visualci login` code waiting to be approved, as `/api/ui/device/{code}` answers it. */
const DEVICE_WAITING = { state: 'pending', client: 'visualci CLI on ada-laptop', expires_in: 240 }

/** The "Used in CI by" row's test list for its shots: DocSpring and Fleetlayer with their logos, and a made-up
 * adopter whose 12,345 stars show as 12.3k. */
const USED_BY_TEST = [
  { name: 'DocSpring', url: 'https://docspring.com', logo: 'docspring.svg', stars: null },
  { name: 'Fleetlayer', url: 'https://fleetlayer.ai', logo: 'fleetlayer.svg', stars: 41 },
  { name: 'Example Charts', url: 'https://example.com', logo: null, stars: 12_345 },
]

/** A `patch` key for the page's own read, wherever its path has an id the list can't name (a snapshot's): `readOf`. */
const PAGE_READ = '$page'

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
const ALL = ['1440-light', '1440-dark', '390-light', '390-dark']

/** The pages: [name, path or async (api) => path, signed in? (true for Ada, or another seeded person's email),
 * variants, and optionally `{ hint }`: the shot is of the window with the hint on the control so labelled open (after
 * `{ unfold }`: clicking the folded page so titled, when the hint is on a page that starts folded), or `{ hover }`: of
 * the window with the mouse on the first element that CSS selector finds and its tooltip open, or
 * `{ action }`: of the window after clicking the button so named, with its toast, or `{ clicks }`: of the window after
 * clicking the buttons (or folded sections' summaries) so named, in order, none of which sends anything, or `{ pdfs }`: the Compare two PDFs page after
 * comparing the sample files so named (sample-pdfs.mjs) in the pickers so labelled, or `{ hold }`: the page while its
 * reads are held, `'all'` (who's signed in too: the app's frame and its skeleton) or `'page'` (the page's own loading
 * state). `{ answer }` answers a read in the browser (path → [status, body]), `{ hosts }` gives the page other API and MCP hosts, and `{ patch }` changes the server's
 * answer to one (path, or PAGE_READ for the page's own → its JSON → the JSON the page gets), and `{ alias }` answers the
 * reads under one path from another path's (prefix → prefix)]. */
export function pages() {
  const WEB = '/api/ui/orgs/acme/projects/web'
  const PICKER = '/api/ui/orgs/acme/repositories'
  const ADDED = { id: 41, total: 1, linked: [{ project: 'web', repository: 'acme/web' }], skipped: [], finished: true, error: null }
  const STOPPED = { ...ADDED, id: 42, total: 3, error: 'acme/site: GitHub answered 502 Bad Gateway' }
  const ACME = '/api/ui/orgs/acme'
  const CARDS = [
    { id: 'pm_1', type: 'card', brand: 'visa', last4: '4242', exp_month: 8, exp_year: 2028, default: true },
    { id: 'pm_2', type: 'card', brand: 'mastercard', last4: '5100', exp_month: 1, exp_year: 2027, default: false },
  ]
  const invoice = (id, number, created, total, status) =>
    ({ id, number, created, description: 'Team plan', total, currency: 'usd', status, pdf: `https://invoice.example/${id}.pdf`, url: `https://invoice.example/${id}` })
  const INVOICES = [invoice('in_3', 'ACME-0003', 1796083200, 4900, 'open'), invoice('in_2', 'ACME-0002', 1793491200, 4900, 'paid'), invoice('in_1', 'ACME-0001', 1790812800, 4900, 'paid')]
  const BLOG = '/api/ui/orgs/side-project/projects/blog'
  const BUILD3 = `${WEB}/builds/3`
  /** Build 3's snapshot so named, changed by `change`. */
  const onBuild3 = (name, change) => ({ [BUILD3]: (d) => ({ ...d, snapshots: d.snapshots.map((s) => (s.name === name ? change(s) : s)) }) })
  /** Its first two changed snapshots, each made only of a change a merged pull request approved. */
  const matching = (d) => {
    let n = 0
    const matches = { build: 4, branch: 'fix-footer', pr_number: 41, label: "matches PR #41's approved change" }
    return { ...d, snapshots: d.snapshots.map((s) => (s.state === 'changed' && !s.review && n++ < 2 ? { ...s, matches } : s)) }
  }
  /** A pull request's changeset with its one suite changed by `change`. */
  const suite = (change) => ({ [PAGE_READ]: (d) => ({ ...d, suites: d.suites.map(change) }) })
  const snapshot = (project, number, name, org = 'acme') => async (api) => {
    const data = await api(`/api/ui/orgs/${org}/projects/${project}/builds/${number}`)
    const row = data.snapshots.find((s) => s.name === name)
    if (!row) throw new Error(`no snapshot ${name} in ${project} build ${number}`)
    return `/${org}/${project}/builds/${number}/snapshots/${row.id}`
  }
  /** The newest build of a branch, for a build the seed adds after the numbered ones. */
  const buildOnBranch = (project, branch) => async (api) => {
    const { builds } = await api(`/api/ui/orgs/acme/projects/${project}`)
    const build = builds.find((b) => b.branch === branch)
    if (!build) throw new Error(`no build of ${branch} in ${project}`)
    return `/acme/${project}/builds/${build.number}`
  }
  /** A snapshot in the newest build of a branch, for a build the seed adds after the numbered ones. */
  const onBranch = (project, branch, name) => async (api) => {
    const { builds } = await api(`/api/ui/orgs/acme/projects/${project}`)
    const build = builds.find((b) => b.branch === branch)
    if (!build) throw new Error(`no build of ${branch} in ${project}`)
    return snapshot(project, build.number, name)(api)
  }
  return bothThemes([
    // The screenshots page's layout, drawn from stand-in screens (sample-gallery.mjs), at desktop only. Outside
    // visualci.yml's published groups (app/, site/): it's checked, never shown on visualci.com.
    ['checks/screenshots-page', '/screenshots/', false, ['1440-light', '1440-dark']],
    ['landing', '/', false, ALL],
    // The "Used in CI by" row, which production hides until an outside project adopts VisualCI: our two, as the list
    // has them, and a made-up adopter with a star count (frontend/src/components/TrustedBy.tsx reads this list)
    ['landing/used-by', '/', false, ALL, { storage: { 'vci-trusted-by-preview': JSON.stringify(USED_BY_TEST) } }],
    // The page a coding agent follows to set VisualCI up, as a browser shows the text file
    ['install-md', '/install.md', false, ALL, { text: true }],
    ['docs/index', '/docs/', false, ALL],
    ['docs/page', '/docs/quick-start/', false, ALL],
    // Local VisualCI's pages: code blocks, and the review screen's screenshots in a page
    ['docs/local', '/docs/local/', false, ALL],
    ['docs/local-review', '/docs/local/review/', false, ALL],
    // README badges: every state and style, from the SVGs a test checks are the server's (sc-8901)
    ['docs/badges', '/docs/badges/', false, ALL],
    // The blog's list (newest first: the order Nathan checks) and a post. Only a post has its title on a row of its
    // own; the list and the docs keep the buttons on the title row.
    ['blog/index', '/blog/', false, ALL],
    ['blog/post', '/blog/weasyprint-case-study/', false, ALL],
    ['changelog', '/changelog/', false, ALL],
    // Plans, credit costs, worked examples and questions (sc-12361); every number comes from the app's plans
    ['pricing', '/pricing/', false, ALL],
    // Compare two PDFs (crates/visualci-wasm in the browser): nothing chosen, two versions of an invoice compared (page 1
    // changed, page 2 the same), and a text file named like a PDF (sample-pdfs.mjs)
    ['tools/compare-pdfs', '/tools/compare-pdfs/', false, ALL],
    ['tools/compare-pdfs/compared', '/tools/compare-pdfs/', false, ALL, { pdfs: { 'Old PDF': 'invoice-v1.pdf', 'New PDF': 'invoice-v2.pdf' } }],
    ['tools/compare-pdfs/error', '/tools/compare-pdfs/', false, ALL, { pdfs: { 'Old PDF': 'invoice-v1.pdf', 'New PDF': 'notes.pdf' } }],
    ['app/orgs', '/', true, ALL],
    // The app's frame: the account menu open for staff, an invitation waiting, the server unreachable, signed out on a
    // private page, an address that's nothing, and the public demo signed out (its reads answered from side-project's
    // public blog, since the seed has no demo)
    ['app/frame/menu-staff', '/acme', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, staff: true }) }, clicks: ['Account'] }],
    ['app/frame/invitation', '/acme', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, invitations: [{ id: '7', organization: { slug: 'lumen', name: 'Lumen' }, role: 'member', invited_by: 'Evelyn Boyd', created_at: NOW }] }) } }],
    ['app/frame/server-error', '/acme', true, ALL, { answer: { '/api/ui/me': [502, { error: 'Bad gateway' }] } }],
    ['app/frame/signed-out', '/acme', false, ALL],
    ['app/frame/not-found', '/acme/web/nothing/at/this-address', true, ALL],
    ['app/frame/demo-signed-out', '/visualci/demo', false, ALL, { alias: { '/api/ui/orgs/visualci/projects/demo': '/api/ui/orgs/side-project/projects/blog' } }],
    ['app/org', '/acme', true, ALL],
    ['app/project/builds', '/acme/web', true, ALL],
    ['app/project/settings', '/acme/web?tab=settings', true, ALL],
    // A public project's README badges, as the server draws them for it (sc-8901)
    ['app/project/settings/badges', '/side-project/blog?tab=settings', true, ALL],
    // Linking to GitLab, nothing saved: gitlab.com's hint, and a self-managed GitLab's access token and its hint
    ['app/project/settings/gitlab', '/acme/web?tab=settings', true, ALL, { fill: { Repository: 'https://gitlab.com/acme/web' }, hint: 'About repository' }],
    ['app/project/settings/gitlab-token', '/acme/web?tab=settings', true, ALL, { fill: { Repository: 'https://gitlab.acme.test/acme/web' }, hint: 'About access token' }],
    ['app/project/settings/codeberg', '/acme/web?tab=settings', true, ALL, { fill: { Repository: 'https://codeberg.org/acme/web' }, hint: 'About repository' }],
    // Remove in the settings' ignored changes, then the toast with Undo (sc-11457): the window only, the request
    // answered in the browser (capture.mjs `action`)
    // Review reminders (sc-12356): posted to a Slack channel, its webhook shown by its last four characters with its
    // last post (Invoices), and turned off, the Slack form dimmed (the marketing site)
    ['app/project/settings/review-reminders-slack', '/acme/invoices?tab=settings', true, ALL],
    ['app/project/settings/review-reminders-off', '/acme/site?tab=settings', true, ALL],
    ['app/project/settings-removed', '/acme/web?tab=settings', true, ALL, { action: 'Remove' }],
    ['app/project/tokens', '/acme/web?tab=tokens', true, ALL],
    // The project page's other states (unshot.mjs, sc-12747), the seed's real answers changed in the browser
    // (`patch`): no builds yet, as an admin with a token and as a member; no tokens; a member's settings and tokens
    ['app/project/empty', '/acme/web', true, ALL, { patch: { [WEB]: (d) => ({ ...d, builds: [] }) } }],
    ['app/project/empty-member', '/acme/web', MEMBER_EMAIL, ALL, { patch: { [WEB]: (d) => ({ ...d, builds: [] }) } }],
    // A self-hosted install's API: the CI snippet says to set VISUALCI_API_URL (capture.mjs `hosts`)
    ['app/project/empty/self-hosted', '/acme/web', true, ALL, { patch: { [WEB]: (d) => ({ ...d, builds: [] }) }, hosts: { api: 'https://visualci.example.com', mcp: 'https://visualci.example.com' } }],
    // A GitLab project with a token and no build yet: the token's lost, then a new one shown once
    ['app/project/empty-gitlab', '/acme/web', true, ALL, { patch: { [WEB]: (d) => ({ ...d, builds: [], project: { ...d.project, forge: 'gitlab', repository_url: 'https://gitlab.com/acme/web' } }) } }],
    ['app/project/empty-gitlab/new-token', '/acme/web', true, ALL, { patch: { [WEB]: (d) => ({ ...d, builds: [], project: { ...d.project, forge: 'gitlab', repository_url: 'https://gitlab.com/acme/web' } }) }, clicks: ['Create a new one'], answer: { [`${WEB}/tokens`]: [200, { token: 'vci_p_example_token_shown_once' }] } }],
    ['app/project/tokens/none', '/acme/web?tab=tokens', true, ALL, { patch: { [WEB]: (d) => ({ ...d, tokens: [] }) } }],
    ['app/project/tokens/member', '/acme/web?tab=tokens', MEMBER_EMAIL, ALL],
    ['app/project/settings/member', '/acme/web?tab=settings', MEMBER_EMAIL, ALL],
    // A token just made, shown once (the request answered in the browser, so the value is the same each run)
    ['app/project/tokens/created', '/acme/web?tab=tokens', true, ALL, { clicks: ['Create token'], answer: { [`${WEB}/tokens`]: [200, { token: 'vci_p_example_token_shown_once' }] } }],
    // Delete's confirmation, opened only
    ['app/project/settings/delete', '/acme/web?tab=settings', true, ALL, { clicks: ['Delete project'] }],
    // A public, open source project; one made private since, with its notice; CI sending from a repository nobody linked
    ['app/project/settings/open-source', '/acme/web?tab=settings', true, ALL, { patch: { [WEB]: (d) => ({ ...d, project: { ...d.project, public: true, open_source: true, open_source_withdrawn: false, open_source_note: 'Public, MIT licence.' } }) } }],
    ['app/project/notice', '/acme/web', true, ALL, { patch: { [WEB]: (d) => ({ ...d, project: { ...d.project, notice: 'The repository for web is private now, so its builds are no longer public.' } }) } }],
    ['app/project/settings/seen-in-ci', '/acme/web?tab=settings', true, ALL, { patch: { [WEB]: (d) => ({ ...d, repository_seen_in_ci: 'https://github.com/acme/web', project: { ...d.project, repository_url: null } }) } }],
    // A local build's pill, its hint open
    ['app/project/local-build', '/acme/web', true, ALL, { patch: { [WEB]: (d) => ({ ...d, builds: d.builds.map((b, i) => (i === 0 ? { ...b, mode: 'local' } : b)) }) }, hover: '.bt-sub .pill' }],
    // The gallery's public list: off, unreadable, and with released versions (the blog's, the seed's one gallery)
    ['app/project/settings/gallery-off', '/side-project/blog?tab=settings', true, ALL, { answer: { [`${BLOG}/gallery`]: [200, { enabled: false, items: [], versions: [] }] } }],
    ['app/project/settings/gallery-error', '/side-project/blog?tab=settings', true, ALL, { answer: { [`${BLOG}/gallery`]: [404, { error: 'not_found' }] } }],
    ['app/project/settings/gallery-versions', '/side-project/blog?tab=settings', true, ALL, { patch: { [`${BLOG}/gallery`]: (d) => ({ ...d, versions: [{ key: 'v1-2-0', label: 'v1.2.0', commit: '4f1c2a9e7b3d5f6a8c0e2b4d6f8a1c3e5b7d9f0a', released_at: '2026-11-30T09:00:00Z', manifest: `${d.manifest_url}?version=v1.2.0` }] }) } }],
    // The default branch's first build: its new snapshots became the baseline, with nothing to review (sc-11290)
    ['app/build/baseline', '/acme/web/builds/1', true, ALL],
    ['app/build/changes', '/acme/web/builds/3', true, ALL],
    ['app/build/approved', '/acme/web/builds/4', true, ALL],
    ['app/build/failed', '/acme/invoices/builds/2', true, ALL],
    // A merge queue build made of two pull requests' approved changes: settled by composition, and it says so
    ['app/build/composed', '/acme/web/builds/10', true, ALL],
    // A build whose gallery publishes a screenshot that visualci.yml's gallery.entries doesn't title: its warning
    ['app/build/gallery-untitled', '/side-project/blog/builds/1', true, ALL],
    // A pull request's build of a branch that left main before #46 merged: #46's changes counted apart, already on main
    ['app/build/already-on-main', '/acme/web/builds/14', true, ALL],
    // Another branch that left main then, with no changes of its own: every change is main's, so it's approved
    ['app/build/all-on-main', buildOnBranch('web', 'footer-links'), true, ALL],
    // A suite CI skipped after a rebase: the branch's pending build isn't in its history, so it waits for a review
    ['app/build/left-out', buildOnBranch('web', 'pricing-copy'), true, ALL],
    // A rejection's note on the whole build (sc-11779): one thread above the snapshots, and Approve resolves it
    ['app/build/review-note', buildOnBranch('web', 'receipt-totals'), true, ALL],
    // Rejected builds say how to clear them (sc-10003): rejected, rejected as flaky, and a rejection a partial build
    // carries from the branch's earlier build
    ['app/build/rejected', buildOnBranch('web', 'signup-button'), true, ALL],
    ['app/build/rejected-flaky', buildOnBranch('web', 'chart-legend'), true, ALL],
    ['app/build/rejected-carried', buildOnBranch('web', 'footer-copy'), true, ALL],
    // A build whose CI runner moved to a newer Ubuntu than its baseline's: the warning says to pin runs-on
    ['app/build/runner-os-changed', buildOnBranch('web', 'runner-upgrade'), true, ALL],
    // The build page's other states (unshot.mjs, sc-12747), build 3's answer changed in the browser (`patch`):
    // - a build that timed out
    // - changes this pull request's build leaves to main's build, which has them unreviewed
    // - two changes made only of approved ones, with Approve all matching
    // - a build allowed to send nothing, which sent nothing (approved automatically)
    // - a local build from a Mac with uncommitted changes
    // - the blog's visualci.yml, as its first build sent it, opened
    ['app/build/error', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: (d) => ({ ...d, build: { ...d.build, state: 'failed', conclusion: 'failed', review_state: 'none', error: 'Timed out: no uploads for 60 minutes, so VisualCI closed this build: the CI job most likely stopped before `visualci build finalize`. Re-run the job to send a new build.' } }) } }],
    ['app/build/inherited', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: (d) => ({ ...d, build: { ...d.build, inherited: { build: 2, branch: 'main', count: 2, note: '2 changes are already on main and unreviewed (build #2)' } } }) } }],
    ['app/build/matching', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: matching } }],
    ['app/build/no-snapshots', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: (d) => ({ ...d, snapshots: [], build: { ...d.build, conclusion: 'unchanged', review_state: 'auto_approved', stats: Object.fromEntries(Object.entries(d.build.stats).map(([k, v]) => [k, typeof v === 'number' ? 0 : v])) } }) } }],
    ['app/build/local', '/acme/web/builds/3', true, ALL, { patch: { [BUILD3]: (d) => ({ ...d, build: { ...d.build, mode: 'local', pr_number: null, environment: 'local-mac', environment_info: { user: 'ada', machine: 'ada-laptop', dirty: true } } }) } }],
    ['app/build/config', '/side-project/blog/builds/1', true, ALL, { clicks: ['visualci.yml'] }],
    // The same change on four snapshots, one row with its count and one approve (sc-12357), and that row opened
    ['app/build/change-group', '/lumen/docs/builds/2', SAME_CHANGE_EMAIL, ALL],
    ['app/build/change-group-open', '/lumen/docs/builds/2', SAME_CHANGE_EMAIL, ALL, { clicks: ['Same change in 4 snapshots'] }],
    // `pages: "1,last"` (sc-12360): the build lists the report that differs only on a left-out page with what the new
    // visualci.yml hides, and the statement's page 3 is "not compared" beside its changed first page
    ['app/build/not-compared', '/almanac/reports/builds/2', PAGES_EMAIL, ALL],
    ['app/snapshot/not-compared', snapshot('reports', 2, 'statement.pdf', 'almanac'), PAGES_EMAIL, ALL],
    ['app/snapshot/image', snapshot('web', 3, 'dashboard/1440-light'), true, ALL],
    ['app/snapshot/pdf', snapshot('web', 3, 'receipt.pdf'), true, ALL],
    // The receipt's masked print time, on page 2 (folded: it shows no change), with its hint open (opened by keyboard,
    // so the page has scrolled to it): the window only, the header still at the top
    ['app/snapshot/pdf-masked-hint', snapshot('web', 3, 'receipt.pdf'), true, ALL, { unfold: 'Page 2', hint: 'Masked text' }],
    // A merge queue build's change whose pull request's approval didn't carry: the notice says why
    ['app/snapshot/not-carried', snapshot('web', 6, 'settings/1440-light'), true, ALL],
    // A page within the project's tolerance (37 changed pixels of 200): its label says how close it came
    ['app/snapshot/within-tolerance', snapshot('web', 3, 'pricing/1440-light'), true, ALL],
    // Unstable snapshots (sc-12728), the (?) open: a rerun's likely cause, and captures that never settled
    ['app/snapshot/unstable-cause', snapshot('web', 2, 'signup/1440-light', 'kestrel'), UNSTABLE_EMAIL, ALL, { hint: 'What does unstable mean?' }],
    ['app/snapshot/unstable-capture', snapshot('web', 3, 'signup/1440-light', 'kestrel'), UNSTABLE_EMAIL, ALL, { hint: 'What does unstable mean?' }],
    // A change that came back to the version it had two builds before (A, B, A): flaky?, its tooltip open (sc-12728)
    ['app/snapshot/flaky', snapshot('web', 6, 'signup/1440-light', 'kestrel'), UNSTABLE_EMAIL, ALL, { hover: '.pill:has-text("flaky?")' }],
    // A page that moved from Letter to A4: its size is the change, named as paper sizes, with no boxes
    ['app/snapshot/size-changed', snapshot('invoices', 2, 'invoice_typical.pdf'), true, ALL],
    // A PDF with no pages, whose base had one: "No pages", a change, never a failure
    ['app/snapshot/no-pages', snapshot('invoices', 2, 'credit_note.pdf'), true, ALL],
    // A PDF the test never sent: its error. A change approved in another pull request, this exact version. Ten lines
    // a PDF moved to another page, the first eight listed with Show all. A text snapshot's ignore rule from visualci.yml, opened.
    ['app/snapshot/failed', snapshot('invoices', 2, 'invoice_long.pdf'), true, ALL],
    ['app/snapshot/approved-elsewhere', snapshot('web', 3, 'checkout/1440-light'), true, ALL, { patch: onBuild3('checkout/1440-light', (s) => ({ ...s, approved_elsewhere: { branch: 'fix-footer', pr_number: 41, build: 4, snapshot_id: s.id, approved_by: 'Grace Hopper', approved_at: NOW } })) }],
    ['app/snapshot/moved-lines', snapshot('web', 3, 'receipt.pdf'), true, ALL, { patch: { [PAGE_READ]: (d) => ({ ...d, moved_lines: Array.from({ length: 10 }, (_, i) => ({ text: `Line item ${i + 1}: Widget, size ${i + 1}`, from_page: 0, to_page: 1 })) }) } }],
    ['app/snapshot/text-ignore-rule', snapshot('web', 3, 'cli/help.txt'), true, ALL, { patch: { [PAGE_READ]: (d) => ({ ...d, snapshot: { ...d.snapshot, ignore_rules: [{ source: 'file', snapshots: 'cli/*.txt', json_paths: [], text_patterns: ['v\\d+\\.\\d+\\.\\d+'] }] } }) }, clicks: ['1 ignore rule applied'] }],
    // A derived picture (visualci.yml `derived`): where it draws each of its screens, outlined with the screen's name.
    // Added: always. Changed: with the Boxes highlight, over the diff's own boxes.
    ['app/snapshot/derived-added', snapshot('site', 2, 'site/pricing'), true, ALL],
    ['app/snapshot/derived-changed', snapshot('site', 2, 'site/landing'), true, ALL],
    // Content a callout pushed down 20 px: the block outlined in green with how far it moved, a reworded line boxed in it.
    ['app/snapshot/moved-block', snapshot('site', 2, 'docs/getting-started'), true, ALL],
    // A real PDF page moved up 23.4 px, a fraction of a pixel: one block found by its ink, the removed rule boxed (sc-12478)
    ['app/snapshot/moved-pdf', snapshot('site', 2, 'press/feature-sheet.pdf'), true, ALL],
    // A paragraph a line longer: its changed lines boxed, everything below one block moved down 61.3 px
    ['app/snapshot/moved-pdf-changed', snapshot('site', 2, 'press/fact-sheet.pdf'), true, ALL],
    // A FAQ's answer panels a shade lighter, under the threshold everywhere: two faint areas, dashed with nothing over the
    // image, each one region in the counts; and the tooltip on hovering one, which says what it is.
    ['app/snapshot/faint-area', snapshot('site', 2, 'docs/faq'), true, ALL],
    ['app/snapshot/faint-area/hover', snapshot('site', 2, 'docs/faq'), true, ALL, { hover: '.faint-area' }],
    // An ignored page in a later build: who ignored it, when, and Remove beside it (#563)
    ['app/snapshot/ignored', onBranch('web', 'receipt-totals', 'receipt.pdf'), true, ALL],
    // The toast after a page action, with Undo: the window only. The action's request is answered in the browser, so
    // the seed doesn't change (capture.mjs `action`)
    ['app/snapshot/ignore-toast', snapshot('web', 3, 'dashboard/1440-light'), true, ALL, { action: 'Always ignore changes in these areas' }],
    // A comment being placed: Comment pressed, each review button where it was, and the hint in the page's header where
    // its numbers were (on a phone, on a line of its own) (sc-11140). The window only; nothing is sent (capture.mjs `clicks`)
    ['app/snapshot/placing-comment', snapshot('web', 3, 'dashboard/1440-light'), true, ALL, { clicks: ['Comment'] }],
    ['app/snapshot/json', snapshot('web', 3, 'api/orders.json'), true, ALL],
    ['app/snapshot/html', snapshot('web', 3, 'emails/welcome.html'), true, ALL],
    ['app/snapshot/text', snapshot('web', 3, 'cli/help.txt'), true, ALL],
    // Unchanged snapshots (web's build 5, on main, is the same as its baseline): the image, every page or the text,
    // with no views of a change and no highlight
    ['app/snapshot/unchanged-image', snapshot('web', 5, 'dashboard/1440-light'), true, ALL],
    ['app/snapshot/unchanged-pdf', snapshot('web', 5, 'receipt.pdf'), true, ALL],
    ['app/snapshot/unchanged-text', snapshot('web', 5, 'cli/help.txt'), true, ALL],
    // A snapshot's history (sc-12364): signup's many builds (rejected on three PRs, approved, inherited, added on
    // main), checkout added once, and invoice_long.pdf, which only ever failed. screenshots_seed.rs checks all three.
    ['app/snapshot/history', async (api) => `${await onBranch('web', 'signup-button', 'signup/1440-light')(api)}/history`, true, ALL],
    ['app/snapshot/history/one', async (api) => `${await snapshot('web', 3, 'checkout/1440-light')(api)}/history`, true, ALL],
    ['app/snapshot/history/empty', async (api) => `${await snapshot('invoices', 2, 'invoice_long.pdf')(api)}/history`, true, ALL],
    // A long history (unshot.mjs, sc-12747), signup's changed in the browser: an approval carried over, one on the base
    // branch, a rejection carried from an earlier build, the oldest image deleted, and only the newest builds listed
    ['app/snapshot/history/long', async (api) => `${await onBranch('web', 'signup-button', 'signup/1440-light')(api)}/history`, true, ALL, {
      patch: {
        [PAGE_READ]: (d) => ({
          ...d,
          more: true,
          steps: d.steps.map((s, i, all) => ({
            ...s,
            decided: [null, { kind: 'carried' }, { kind: 'inherited', build: null }, { kind: 'rejection_carried', build: null }][i] ?? s.decided,
            image: i === all.length - 1 ? null : s.image,
          })),
        }),
      },
    }],
    // A pull request's changes against its fork point (#42, web's checkout redesign); its suite before any build has
    // finished comparing (no base or entries yet, as the server sends it); and one with no changes against the base
    ['app/pull', '/acme/web/pulls/42', true, ALL],
    ['app/pull/comparing', '/acme/web/pulls/42', true, ALL, { patch: suite((s) => ({ ...s, finished: false, base_build: null, entries: [], counts: { added: 0, changed: 0, removed: 0 }, pending: 0 })) }],
    ['app/pull/no-changes', '/acme/web/pulls/42', true, ALL, { patch: suite((s) => ({ ...s, entries: [], counts: { added: 0, changed: 0, removed: 0 }, pending: 0 })) }],
    // The slider and diff views, last of the snapshot pages: a ?mode= link is remembered, like the buttons.
    ['app/snapshot/slider', async (api) => `${await snapshot('web', 3, 'dashboard/1440-light')(api)}?mode=slider`, true, ALL],
    // The diff view: its own Highlight, starting with boxes like Side by side.
    ['app/snapshot/diff', async (api) => `${await snapshot('web', 3, 'dashboard/1440-light')(api)}?mode=diff`, true, ALL],
    // The onion skin: this build over the baseline at half opacity, nothing drawn on the images
    ['app/snapshot/onion', async (api) => `${await snapshot('web', 3, 'dashboard/1440-light')(api)}?mode=onion`, true, ALL],
    // The repository picker: 60 of Acme's 1,260 repositories, so it says search finds the rest (web already a project,
    // some only written to, some archived), a search that offers signing in again to search GitHub,
    // and side-project's pick half made
    ['app/repositories', '/acme/repositories', true, ALL],
    ['app/repositories/search', '/acme/repositories?q=pdf', true, ALL],
    ['app/repositories/progress', '/side-project/repositories', true, ALL],
    // An installation that covers only the repositories picked on GitHub: one line says a new one is chosen there, and
    // after a refresh that listed nothing new, it says so (the count kept before leaving for GitHub's sign-in)
    ['app/repositories/selected', '/katherine/repositories', NEWCOMER_EMAIL, ALL],
    // The picker's other states (unshot.mjs, sc-12747), the seed's answers changed in the browser (`patch`): no
    // repositories, a search that matches none, two GitHub accounts, a repository that's already a project, GitLab and
    // Codeberg beside GitHub, and the one repository picked on GitHub, ticked
    ['app/repositories/empty', '/acme/repositories', true, ALL, { patch: { [PICKER]: (d) => ({ ...d, repositories: [], total: 0, sync: 'done', installations: d.installations.map((i) => ({ ...i, listed: 0, total: 0 })) }) } }],
    ['app/repositories/no-match', '/acme/repositories?q=kubernetes', true, ALL, { patch: { [PICKER]: (d) => ({ ...d, repositories: [], total: 0, query: 'kubernetes', search: 'local' }) } }],
    ['app/repositories/accounts', '/acme/repositories', true, ALL, { patch: { [PICKER]: (d) => ({ ...d, installations: [...d.installations, { ...d.installations[0], installation_id: '99', account_login: 'acme-labs', listed: 12, total: 12 }] }) } }],
    ['app/repositories/already-a-project', '/acme/repositories', true, ALL, { patch: { [PICKER]: (d) => ({ ...d, repositories: d.repositories.map((r, i) => (i === 0 ? { ...r, can_add: false, project: 'web' } : r)) }) } }],
    ['app/repositories/other-forges', '/acme/repositories', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, user: { ...d.user, identities: [...d.user.identities, { forge: 'gitlab', login: 'ada' }, { forge: 'forgejo', login: 'ada' }] } }) } }],
    ['app/repositories/selected/ticked', '/katherine/repositories?installation=3', NEWCOMER_EMAIL, ALL, { patch: { '/api/ui/orgs/katherine/repositories': (d) => ({ ...d, repositories: d.repositories.filter((r) => r.can_add).slice(0, 1), total: 1 }) } }],
    // A pick made into projects: one added, with the two first steps as equals; and one that stopped on an error
    ['app/repositories/added', '/acme/repositories', true, ALL, { patch: { [PICKER]: (d) => ({ ...d, running: ADDED }), '/api/ui/orgs/acme': (d) => ({ ...d, setup: { ...d.setup, next: 'connect_agent' } }) }, answer: { '/api/ui/orgs/acme/repository-imports/41': [200, ADDED] } }],
    ['app/repositories/stopped', '/acme/repositories', true, ALL, { patch: { [PICKER]: (d) => ({ ...d, running: STOPPED }) }, answer: { '/api/ui/orgs/acme/repository-imports/42': [200, STOPPED] } }],
    ['app/repositories/selected/refreshed', '/katherine/repositories', NEWCOMER_EMAIL, ALL, { storage: { 'vci-refreshed:katherine:3': '1' } }],
    // GitLab (sc-11968): Mary, signed in only with GitLab, gets the GitLab page; a URL it can't take says why (the request
    // answered in the browser); a project waiting for VisualCI's bot, here and on its own page; a linked one's webhook
    ['app/repositories/gitlab', '/orbit/repositories', GITLAB_EMAIL, ALL],
    ['app/repositories/gitlab-error', '/orbit/repositories', GITLAB_EMAIL, ALL, {
      fill: { 'GitLab project URL': 'https://github.com/orbit/rover' },
      clicks: ['Add project'],
      answer: { '/api/ui/orgs/orbit/gitlab-projects': [400, { error: 'bad_request', description: 'Not a GitLab project URL' }] },
    }],
    // A project URL on a GitLab the organization hasn't added: offered to add it, in place of an error (decided in the
    // browser: nothing is sent)
    ['app/repositories/gitlab-other', '/orbit/repositories', GITLAB_EMAIL, ALL, {
      fill: { 'GitLab project URL': 'https://gitlab.orbit.test/orbit/rover' },
      clicks: ['Add project'],
    }],
    ['app/repositories/gitlab-waiting', '/orbit/repositories?source=gitlab&waiting=rover', GITLAB_EMAIL, ALL],
    ['app/project/gitlab-waiting', '/orbit/rover', GITLAB_EMAIL, ALL],
    ['app/project/settings/gitlab-webhook', '/orbit/lander?tab=settings', GITLAB_EMAIL, ALL],
    // A link a sync lost (sc-11971): the project's page says why with the fix, and its settings offer to link it again
    // (GitLab's waits for the bot, with Check again)
    ['app/project/link-lost/github', '/relay/beacon', LINK_LOST_EMAIL, ALL],
    ['app/project/settings/link-lost/github', '/relay/beacon?tab=settings', LINK_LOST_EMAIL, ALL],
    ['app/project/link-lost/gitlab', '/relay/probe', LINK_LOST_EMAIL, ALL],
    ['app/project/settings/link-lost/gitlab', '/relay/probe?tab=settings', LINK_LOST_EMAIL, ALL],
    ['app/project/link-lost/codeberg', '/relay/signal', LINK_LOST_EMAIL, ALL],
    ['app/project/settings/link-lost/codeberg', '/relay/signal?tab=settings', LINK_LOST_EMAIL, ALL],
    // Codeberg (sc-8518): Joan, signed in only with Codeberg, gets the Codeberg page; a repository VisualCI's bot can't
    // write to yet says what to do (answered in the browser); a linked repository's CI setup and its webhook, waiting
    // for its admin, then back from the one-click setup
    ['app/repositories/codeberg', '/nebula/repositories', CODEBERG_EMAIL, ALL],
    ['app/repositories/codeberg-error', '/nebula/repositories', CODEBERG_EMAIL, ALL, {
      fill: { 'Repository URL': 'https://codeberg.org/nebula/rocket' },
      clicks: ['Add repository'],
      answer: {
        '/api/ui/orgs/nebula/forgejo-projects': [400, {
          error: 'bad_request',
          description: "VisualCI can't reach nebula/rocket yet. Add visualci as a collaborator with Write access, then try again.",
        }],
      },
    }],
    ['app/project/codeberg-setup', '/nebula/comet', CODEBERG_EMAIL, ALL],
    ['app/project/settings/codeberg-webhook', '/nebula/comet?tab=settings', CODEBERG_EMAIL, ALL],
    ['app/project/settings/codeberg-webhook-added', '/nebula/comet?tab=settings&hook=added', CODEBERG_EMAIL, ALL],
    ['app/project/settings/codeberg-webhook-not-admin', '/nebula/comet?tab=settings&hook=not-admin', CODEBERG_EMAIL, ALL],
    // A personal organization's checklist: Ada's own installation, and Acme's listed under "Your other GitHub installations"
    ['app/org/personal', '/side-project', true, ALL],
    // A newcomer's organization: the GitHub App installed, no project yet, so "How did you hear about VisualCI?" shows
    // below Projects (its one state: until the organization's first project)
    ['app/org/newcomer', '/katherine', NEWCOMER_EMAIL, ALL],
    // The setup checklist's install step: the installation just set up (from GitHub's Setup URL), one installed on
    // another account to set up, one set up in another organization, and the hint on picking repositories; then the
    // same step before anything is installed
    ['app/org/setup/installations', `/katherine?setup=install_github_app&installation=3`, NEWCOMER_EMAIL, ALL, { patch: { '/api/ui/orgs/katherine': (d) => ({ ...d, setup: { ...d.setup, github_sync: 'done', installations: [{ installation_id: '71', account_login: 'katherine-labs', account_type: 'Organization', organization: null }, { installation_id: '72', account_login: 'side-project', account_type: 'Organization', organization: 'side-project' }], github: [{ installation_id: '3', account_login: 'katherine', result: { installation_id: '3', account_login: 'katherine', organization: 'katherine', organization_created: false, note: null } }] } }) } }],
    ['app/org/setup/installations/help', `/katherine?setup=install_github_app&installation=3`, NEWCOMER_EMAIL, ALL, { patch: { '/api/ui/orgs/katherine': (d) => ({ ...d, setup: { ...d.setup, github_sync: 'done', installations: [{ installation_id: '71', account_login: 'katherine-labs', account_type: 'Organization', organization: null }, { installation_id: '72', account_login: 'side-project', account_type: 'Organization', organization: 'side-project' }], github: [{ installation_id: '3', account_login: 'katherine', result: { installation_id: '3', account_login: 'katherine', organization: 'katherine', organization_created: false, note: null } }] } }) }, hover: '.setup-row .help-btn' }],
    ['app/org/setup/not-installed', '/katherine?setup=install_github_app', NEWCOMER_EMAIL, ALL, { patch: { '/api/ui/orgs/katherine': (d) => ({ ...d, setup: { ...d.setup, github_sync: 'done', installations: [], github: [], steps: d.setup.steps.map((st) => (st.key === 'install_github_app' ? { ...st, done: false } : st)), next: 'install_github_app' } }) } }],
    // The CI step with no project yet, and the review step with no coding agent connected
    ['app/org/setup/ci-no-project', '/katherine?setup=add_to_ci', NEWCOMER_EMAIL, ALL],
    ['app/org/setup/review', '/katherine?setup=review_changes', NEWCOMER_EMAIL, ALL],
    // A GitLab newcomer's: a GitLab project first, never the GitHub App, and the line for someone who already uses
    // VisualCI with another sign-in, closed and tapped open as on a phone (tabbing to it there scrolls the page, which
    // closes a hint as it opens)
    ['app/org/gitlab-newcomer', '/dorothy', GITLAB_NEWCOMER_EMAIL, ALL],
    ['app/org/gitlab-newcomer/link-hint', '/dorothy', GITLAB_NEWCOMER_EMAIL, ALL, { tap: 'Already use VisualCI with another sign-in?' }],
    // The organization's settings, for its admin and (read-only) for a member whose access follows GitHub
    ['app/org/settings', '/acme/settings', true, ALL],
    // A field's hint, open: the slug's
    ['app/org/settings/slug-hint', '/acme/settings', true, ALL, { hint: 'About slug' }],
    ['app/org/settings/member', '/acme/settings', MEMBER_EMAIL, ALL],
    // Your own GitLab's form, opened by Add this GitLab with the address filled in
    ['app/org/settings/gitlab-add', '/acme/settings?gitlab=https://gitlab.acme.test', true, ALL],
    ['app/billing/team', '/acme/billing', true, ALL],
    ['app/billing/free', '/side-project/billing', true, ALL],
    // A member sees the plans but can't change them
    ['app/billing/member', '/acme/billing', MEMBER_EMAIL, ALL],
    // Free credits used up: the notice names Team's allowance
    ['app/billing/free/used-up', '/side-project/billing', true, ALL, { patch: { '/api/ui/orgs/side-project': (d) => ({ ...d, usage: { ...d.usage, out_of_credits: true, credit_override: null, included_credits: 25000, credits_this_month: 25000 } }) } }],
    // Subscribed, but the plan hasn't started: the first invoice is still open
    ['app/billing/free/payment-due', '/side-project/billing', true, ALL, { patch: { '/api/ui/orgs/side-project': (d) => ({ ...d, subscribed: true }) } }],
    // Automatic reloads paused after a failed payment, with a limit set (its most a month beside it)
    ['app/billing/reloads-paused', '/acme/billing', true, ALL, { patch: { [ACME]: (d) => ({ ...d, usage: { ...d.usage, reloads_paused: true, auto_reload_packs: 3 } }) } }],
    // A self-hosted server, with no payments set up
    ['app/billing/self-hosted', '/side-project/billing', true, ALL, { patch: { '/api/ui/billing/plans': (d) => ({ ...d, stripe_enabled: false }) } }],
    ['app/billing/usage', '/acme/billing/usage', true, ALL],
    ['app/billing/usage/empty', '/acme/billing/usage', true, ALL, { patch: { [ACME]: (d) => ({ ...d, history: [], usage_by_project: [] }) } }],
    // Stripe's answers stand in for the cards and invoices on file
    ['app/billing/payment-methods', '/acme/billing/payment-methods', true, ALL, { answer: { [`${ACME}/billing/payment-methods`]: [200, { methods: CARDS }] } }],
    ['app/billing/payment-methods/none', '/acme/billing/payment-methods', true, ALL, { answer: { [`${ACME}/billing/payment-methods`]: [200, { methods: [] }] } }],
    ['app/billing/invoices', '/acme/billing/invoices', true, ALL, { answer: { [`${ACME}/billing/invoices`]: [200, { invoices: INVOICES, has_more: false }] } }],
    ['app/billing/invoices/none', '/acme/billing/invoices', true, ALL, { answer: { [`${ACME}/billing/invoices`]: [200, { invoices: [], has_more: false }] } }],
    // A Team organization with its month and its pack credits used up: the notice (Grace is Studio's admin)
    ['app/billing/out-of-credits', '/studio/billing', MEMBER_EMAIL, ALL],
    // The two quotas, each named for the projects that draw on it: only open source (the pool alone), the pool used
    // up, and both kinds. Private only is Acme's above, and a newcomer's is Katherine's.
    ['app/quotas/orgs', '/', QUOTAS_EMAIL, ALL],
    ...[
      ['open-source', 'parsekit'],
      ['pool-full', 'openmaps'],
      ['both', 'northwind'],
    ].flatMap(([state, org]) => [
      [`app/quotas/${state}`, `/${org}`, QUOTAS_EMAIL, ALL],
      [`app/quotas/${state}/billing`, `/${org}/billing`, QUOTAS_EMAIL, ALL],
    ]),
    ['app/quotas/newcomer/billing', '/katherine/billing', NEWCOMER_EMAIL, ALL],
    // A fork that stopped counting as open source: the notice names its parent's licence and the branch (sc-12057)
    ['app/quotas/fork-without-licence/billing', '/maplab/billing', QUOTAS_EMAIL, ALL],
    ['app/account', '/account', true, ALL],
    // Mail to the person's address bounced, or was delayed three times and optional emails paused (Postmark's bounce
    // webhook): the notice names the address, what the receiving server said, and "Send again"
    ['app/account/mail-bounced', '/account', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, mail_hold: { address: d.user.email, state: 'bounced', reason: 'The server responded with a permanent error: 550 5.1.1 mailbox unavailable.', since: '2026-12-13T08:35:41Z' } }) } }],
    ['app/account/mail-paused', '/account', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, mail_hold: { address: d.user.email, state: 'paused', reason: 'Message delayed due to network troubles.', until: '2026-12-20T08:35:41Z' } }) } }],
    ...cigenShots(ALL),
    // `visualci login`'s approval page: a code waiting (its read answered in the browser, so its minutes left don't
    // follow the server's clock), one approved already, and one that expired
    ['app/device/waiting', '/device?code=BCDF-GHJK', true, ALL, { answer: { '/api/ui/device/BCDF-GHJK': [200, DEVICE_WAITING] } }],
    ['app/device/approved', '/device?code=BCDF-GHJK', true, ALL, { answer: { '/api/ui/device/BCDF-GHJK': [200, { state: 'approved' }] } }],
    ['app/device/expired', '/device?code=BCDF-GHJK', true, ALL, { answer: { '/api/ui/device/BCDF-GHJK': [200, { state: 'expired' }] } }],
    // Loading states, held so they stay (sc-11292): the frame and a skeleton while the first reads finish, then each
    // page's own. Checked, never published (checks/).
    ['checks/loading/frame', '/acme/web/builds/3', true, ALL, { hold: 'all' }],
    ['checks/loading/org', '/acme', true, ALL, { hold: 'page' }],
    ['checks/loading/project', '/acme/web', true, ALL, { hold: 'page' }],
    ['checks/loading/build', '/acme/web/builds/3', true, ALL, { hold: 'page' }],
  ])
}

/** The scales each page is taken at: the app's, which the public gallery publishes, at 1x and again at 2x (`<variant>-2x`)
 * for high-density screens; every other page at 1x. */
export const scalesOf = (name) => (name.startsWith('app/') ? [1, 2] : [1])

/** The snapshot names capture.mjs's screenshots get once visual.sh uploads them under `screenshots/`, without taking
 * any: what `visualci config check --names` checks against visualci.yml's gallery (gallery-names.mjs). */
export function snapshotNames(list = pages()) {
  return list.flatMap(([name, , , variants]) =>
    variants.flatMap((v) => scalesOf(name).map((scale) => `screenshots/${name}/${v}${scale === 2 ? '-2x' : ''}`)),
  )
}

/** The pages, refused when one has a width in only one theme: the public gallery shows each screen in the reader's
 * theme, and a page taken light only showed light screenshots in dark mode (4 Dec 2026, "Org, personal" and
 * "Repositories, search" on visualci.com/screenshots/). */
export function bothThemes(list) {
  const missing = list.flatMap(([name, , , variants]) =>
    [...new Set(variants.map((v) => v.split('-')[0]))].flatMap((width) =>
      ['light', 'dark'].filter((theme) => !variants.includes(`${width}-${theme}`)).map((theme) => `${name} ${width}-${theme}`),
    ),
  )
  if (missing.length) throw new Error(`screenshots in one theme only, add the other: ${missing.join(', ')}`)
  return list
}
