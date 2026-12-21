// The app's frame, organizations' and projects' pages, and adding repositories (the forges' own in pages-forges.mjs).
// pages.mjs describes each entry's fields.

import { forgeShots } from './pages-forges.mjs'
import { ALL, MEMBER_EMAIL, NEWCOMER_EMAIL, NOW, WEB, WIDE } from './pages-common.mjs'

const PICKER = '/api/ui/orgs/acme/repositories'

const ADDED = { id: 41, total: 1, linked: [{ project: 'web', repository: 'acme/web' }], skipped: [], finished: true, error: null }

const STOPPED = { ...ADDED, id: 42, total: 3, error: 'acme/site: GitHub answered 502 Bad Gateway' }

const BLOG = '/api/ui/orgs/side-project/projects/blog'

/** The repository picker with its GitHub listing in the state `state`. */
const sync = (state) => ({ patch: { '/api/ui/orgs/acme/repositories': (d) => ({ ...d, sync: state }) } })

export function projectShots() {
  return [
    ['app/orgs', '/', true, ALL],
    // The app's frame: the account menu open for staff, an invitation waiting, the server unreachable, signed out on a
    // private page, an address that's nothing, and the public demo signed out (its reads answered from side-project's
    // public blog, since the seed has no demo)
    ['app/frame/menu-staff', '/acme', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, staff: true }) }, clicks: ['Account'] }],
    ['app/frame/invitation', '/acme', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, invitations: [{ id: '7', organization: { slug: 'lumen', name: 'Lumen' }, role: 'member', invited_by: 'Evelyn Boyd', created_at: NOW }] }) } }],
    ['app/frame/server-error', '/acme', true, ALL, { answer: { '/api/ui/me': [502, { error: 'Bad gateway' }] } }],
    ['app/frame/signed-out', '/acme', false, ALL],
    ['app/frame/not-found', '/acme/web/nothing/at/this-address', true, ALL],
    // A project that isn't there (unshot.mjs, sc-12911)
    ['app/project/not-found', '/acme/no-such-project', true, ALL],
    ['app/frame/demo-signed-out', '/visualci/demo', false, ALL, { alias: { '/api/ui/orgs/visualci/projects/demo': '/api/ui/orgs/side-project/projects/blog' } }],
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
    // A webhook and a Slack webhook that haven't sent anything yet
    ['app/project/settings/nothing-sent-yet', '/acme/invoices?tab=settings', true, ALL, { patch: { '/api/ui/orgs/acme/projects/invoices': (d) => ({ ...d, project: { ...d.project, webhook: { url: 'https://hooks.example.com/visualci', secret_set: true, events: ['build.completed'], last_delivery: null }, slack_webhook: d.project.slack_webhook && { ...d.project.slack_webhook, last_delivery: null } } }) } }],
    ['app/project/settings-removed', '/acme/web?tab=settings', true, ALL, { action: 'Remove' }],
    ['app/project/tokens', '/acme/web?tab=tokens', true, ALL],
    // The project page's other states (unshot.mjs, sc-12747), the seed's real answers changed in the browser
    // (`patch`): no builds yet, as an admin with a token and as a member; no tokens; a member's settings and tokens
    ['app/project/empty', '/acme/web', true, ALL, { patch: { [WEB]: (d) => ({ ...d, builds: [] }) } }],
    ['app/project/empty-member', '/acme/web', MEMBER_EMAIL, ALL, { patch: { [WEB]: (d) => ({ ...d, builds: [] }) } }],
    // Builds sent by hand only (an agent's first build over MCP): CI is still the next step, under them
    ['app/project/sent-by-hand', '/acme/web', true, ALL, { patch: { [WEB]: (d) => ({ ...d, builds: d.builds.slice(0, 1), ci_build_seen: false }) } }],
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
    // Only listed people approve, with the list empty; and a repository another organization links, offered here
    ['app/project/settings/approvers-only', '/acme/web?tab=settings', true, ALL, { patch: { [WEB]: (d) => ({ ...d, project: { ...d.project, approvers_mode: 'only', approvers: [] } }) } }],
    ['app/project/settings/move', '/acme/web?tab=settings', true, ALL, { fill: { Repository: 'https://github.com/kestrel/web' }, answer: { [`PATCH ${WEB}`]: [409, { error: 'linked_elsewhere', description: 'kestrel/web is linked to Kestrel. A repository belongs to one organization.' }] }, clicks: ['Save changes'] }],
    ['app/project/settings/open-source', '/acme/web?tab=settings', true, ALL, { patch: { [WEB]: (d) => ({ ...d, project: { ...d.project, public: true, open_source: true, open_source_withdrawn: false, open_source_note: 'Public, MIT licence.' } }) } }],
    ['app/project/notice', '/acme/web', true, ALL, { patch: { [WEB]: (d) => ({ ...d, project: { ...d.project, notice: 'The repository for web is private now, so its builds are no longer public.' } }) } }],
    ['app/project/settings/seen-in-ci', '/acme/web?tab=settings', true, ALL, { patch: { [WEB]: (d) => ({ ...d, repository_seen_in_ci: 'https://github.com/acme/web', project: { ...d.project, repository_url: null } }) } }],
    // A local build's pill, its hint open
    // An older build nobody reviewed, behind a newer one on its branch: "covered by", with its hint
    ['app/project/covered-build', '/acme/web', true, WIDE, { patch: { [WEB]: (d) => ({ ...d, builds: d.builds.map((b, i) => (i === 1 ? { ...b, review_state: 'pending', replaced_by: d.builds[0].number } : b)) }) }, hover: '.pill:has-text("covered by")' }],
    ['app/project/local-build', '/acme/web', true, ALL, { patch: { [WEB]: (d) => ({ ...d, builds: d.builds.map((b, i) => (i === 0 ? { ...b, mode: 'local' } : b)) }) }, hover: '.bt-sub .pill' }],
    // The gallery's public list: off, unreadable, and with released versions (the blog's, the seed's one gallery)
    ['app/project/settings/gallery-off', '/side-project/blog?tab=settings', true, ALL, { answer: { [`${BLOG}/gallery`]: [200, { enabled: false, items: [], versions: [] }] } }],
    ['app/project/settings/gallery-error', '/side-project/blog?tab=settings', true, ALL, { answer: { [`${BLOG}/gallery`]: [404, { error: 'not_found' }] } }],
    ['app/project/settings/gallery-versions', '/side-project/blog?tab=settings', true, ALL, { patch: { [`${BLOG}/gallery`]: (d) => ({ ...d, versions: [{ key: 'v1-2-0', label: 'v1.2.0', commit: '4f1c2a9e7b3d5f6a8c0e2b4d6f8a1c3e5b7d9f0a', released_at: '2026-11-30T09:00:00Z', manifest: `${d.manifest_url}?version=v1.2.0` }] }) } }],
    // The repository picker: 60 of Acme's 1,260 repositories, so it says search finds the rest (web already a project,
    // some only written to, some archived), a search that offers signing in again to search GitHub,
    // and side-project's pick half made
    ['app/repositories', '/acme/repositories', true, ALL],
    // The listing from the last GitHub sign-in: loading, failed (Try again), and the sign-in expired
    ['app/repositories/github-sync/loading', '/acme/repositories', true, ALL, { ...sync('syncing'), spinning: true }],
    ['app/repositories/github-sync/failed', '/acme/repositories', true, ALL, sync('failed')],
    ['app/repositories/github-sync/sign-in-again', '/acme/repositories', true, ALL, sync('sign_in_again')],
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
    ['app/repositories/rate-limited', '/acme/repositories?q=pdf', true, ALL, { patch: { [PICKER]: (d) => ({ ...d, search: 'rate_limited' }) } }],
    ['app/repositories/search-unavailable', '/acme/repositories?q=pdf', true, ALL, { patch: { [PICKER]: (d) => ({ ...d, search: 'unavailable' }) } }],
    ['app/repositories/other-forges', '/acme/repositories', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, user: { ...d.user, identities: [...d.user.identities, { forge: 'gitlab', login: 'ada' }, { forge: 'forgejo', login: 'ada' }] } }) } }],
    ['app/repositories/selected/ticked', '/katherine/repositories?installation=3', NEWCOMER_EMAIL, ALL, { patch: { '/api/ui/orgs/katherine/repositories': (d) => ({ ...d, repositories: d.repositories.filter((r) => r.can_add).slice(0, 1), total: 1 }) } }],
    // A pick made into projects: one added, with the two first steps as equals; and one that stopped on an error
    ['app/repositories/added', '/acme/repositories', true, ALL, { patch: { [PICKER]: (d) => ({ ...d, running: ADDED }), '/api/ui/orgs/acme': (d) => ({ ...d, setup: { ...d.setup, next: 'connect_agent' } }) }, answer: { '/api/ui/orgs/acme/repository-imports/41': [200, ADDED] } }],
    // One added to an organization whose setup is done: the next step is the new project's CI
    ['app/repositories/another-project', '/acme/repositories', true, ALL, { patch: { [PICKER]: (d) => ({ ...d, running: ADDED }), '/api/ui/orgs/acme': (d) => ({ ...d, setup: { ...d.setup, next: null } }) }, answer: { '/api/ui/orgs/acme/repository-imports/41': [200, ADDED] } }],
    ['app/repositories/stopped', '/acme/repositories', true, ALL, { patch: { [PICKER]: (d) => ({ ...d, running: STOPPED }) }, answer: { '/api/ui/orgs/acme/repository-imports/42': [200, STOPPED] } }],
    ['app/repositories/selected/refreshed', '/katherine/repositories', NEWCOMER_EMAIL, ALL, { storage: { 'vci-refreshed:katherine:3': '1' } }],
    ...forgeShots({ ALL, NOW }),
  ]
}
