// An organization's settings and billing, the quotas, the account and `visualci login`'s page. pages.mjs describes
// each entry's fields.

import { cigenShots } from './cigen-shots.mjs'
import { ALL, MEMBER_EMAIL, NEWCOMER_EMAIL, QUOTAS_EMAIL } from './pages-common.mjs'

/** Radia, VisualCI staff, admin of Spanning: the staff pages (app/src/domain/demo/staff.rs). */
const STAFF_EMAIL = 'radia@example.com'

/** Dorothy, new and signed in only with GitLab: her own organization, no project yet (demo/gitlab.rs). */
const GITLAB_NEWCOMER_EMAIL = 'dorothy@example.com'

/** A `visualci login` code waiting to be approved, as `/api/ui/device/{code}` answers it. */
const DEVICE_WAITING = { state: 'pending', client: 'visualci CLI on ada-laptop', expires_in: 240 }

const ACME = '/api/ui/orgs/acme'

/** Katherine's organization before the GitHub App is installed anywhere she can reach. */
const NOT_INSTALLED = (d) => ({ ...d, setup: { ...d.setup, github_sync: 'done', installations: [], github: [], steps: d.setup.steps.map((st) => (st.key === 'install_github_app' ? { ...st, done: false } : st)), next: 'install_github_app' } })

const CARDS = [
  { id: 'pm_1', type: 'card', brand: 'visa', last4: '4242', exp_month: 8, exp_year: 2028, default: true },
  { id: 'pm_2', type: 'card', brand: 'mastercard', last4: '5100', exp_month: 1, exp_year: 2027, default: false },
]

const invoice = (id, number, created, total, status) =>
  ({ id, number, created, description: 'Team plan', total, currency: 'usd', status, pdf: `https://invoice.example/${id}.pdf`, url: `https://invoice.example/${id}` })

const INVOICES = [invoice('in_3', 'ACME-0003', 1796083200, 4900, 'open'), invoice('in_2', 'ACME-0002', 1793491200, 4900, 'paid'), invoice('in_1', 'ACME-0001', 1790812800, 4900, 'paid')]

export function orgShots() {
  return [
    ['app/org', '/acme', true, ALL],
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
    // "Tell us what you need" below the steps, opened; then setup after a project made by hand, with no App: the step
    // after the install opens, and installing is no longer the primary button
    ['app/org/setup/request', '/katherine?setup=install_github_app', NEWCOMER_EMAIL, ALL, { patch: { '/api/ui/orgs/katherine': NOT_INSTALLED }, clicks: ['Tell us what you need'] }],
    ['app/org/setup/after-by-hand', '/katherine', NEWCOMER_EMAIL, ALL, { patch: { '/api/ui/orgs/katherine': (d) => ({ ...NOT_INSTALLED(d), projects: [{ slug: 'pdf-acceptance', name: 'PDF acceptance', last_build: null }] }) } }],
    // The CI step with no project yet, and the review step with no coding agent connected
    ['app/org/setup/ci-no-project', '/katherine?setup=add_to_ci', NEWCOMER_EMAIL, ALL],
    ['app/org/setup/review', '/katherine?setup=review_changes', NEWCOMER_EMAIL, ALL],
    // A GitLab newcomer's: a GitLab project first, never the GitHub App; and the account menu, with "Link another
    // sign-in" for someone who may already use VisualCI with another sign-in
    ['app/org/gitlab-newcomer', '/dorothy', GITLAB_NEWCOMER_EMAIL, ALL],
    ['app/org/gitlab-newcomer/account-menu', '/dorothy', GITLAB_NEWCOMER_EMAIL, ALL, { clicks: ['Account'] }],
    // The organization's settings, for its admin and (read-only) for a member whose access follows GitHub
    ['app/org/settings', '/acme/settings', true, ALL],
    // A field's hint, open: the slug's
    ['app/org/settings/slug-hint', '/acme/settings', true, ALL, { hint: 'About slug' }],
    ['app/org/settings/member', '/acme/settings', MEMBER_EMAIL, ALL],
    // A GitLab server of its own, with its callback URL; then its form, opened by Add this GitLab with the address in
    ['app/org/settings/servers', '/acme/settings#gitlab', true, ALL, { patch: { '/api/ui/orgs/acme': (d) => ({ ...d, gitlab_instances: [{ id: '1', forge: 'gitlab', base_url: 'https://gitlab.acme.test', client_id: 'visualci', sign_in_url: '/auth/gitlab-1', callback_url: 'https://app.visualci.com/auth/gitlab-1/callback', created_at: '2026-11-20T09:00:00Z' }] }) } }],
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
    ['app/quotas/newcomer/billing', '/katherine/billing', NEWCOMER_EMAIL, ALL],
    // A fork that stopped counting as open source: the notice names its parent's licence and the branch (sc-12057)
    ['app/quotas/fork-without-licence/billing', '/maplab/billing', QUOTAS_EMAIL, ALL],
    // The rest of these pages' states (unshot.mjs, sc-12911). An organization with no GitHub App and its checklist
    // hidden; no organization yet; an invitation sent, with one waiting; the App's installations, one on a personal
    // account and suspended, then none; and a plan with no credit limit
    ['app/org/not-installed', '/katherine', NEWCOMER_EMAIL, ALL, { patch: { '/api/ui/orgs/katherine': (d) => ({ ...d, setup: { ...d.setup, shown: false, github: [] } }) } }],
    // Settings' "Create a project by hand" (no App installed) lands with the form open
    ['app/org/create-by-hand', '/katherine?create=1', NEWCOMER_EMAIL, ALL, { patch: { '/api/ui/orgs/katherine': (d) => ({ ...d, setup: { ...d.setup, github_sync: 'done', installations: [], github: [], steps: d.setup.steps.map((st) => (st.key === 'install_github_app' ? { ...st, done: false } : st)), next: 'install_github_app' } }) } }],
    ['app/orgs/first', '/', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, organizations: [] }) } }],
    ['app/org/settings/invited', '/acme/settings', true, ALL, { patch: { [ACME]: (d) => ({ ...d, invitations: [{ id: '9', invitee: 'hedy@example.com', role: 'member', created_at: '2026-11-20T13:00:00Z' }] }) }, fill: { 'Email address or GitHub login': 'margaret' }, answer: { [`POST ${ACME}/invitations`]: [201, {}] }, clicks: ['Invite'] }],
    ['app/org/settings/installations', '/acme/settings', true, ALL, { patch: { [ACME]: (d) => ({ ...d, github_installations: [...d.github_installations, { installation_id: '98', account_login: 'ada', account_type: 'User', suspended: true, repositories: 1 }] }) } }],
    ['app/org/settings/no-installation', '/acme/settings', true, ALL, { patch: { [ACME]: (d) => ({ ...d, github_installations: [] }) } }],
    ['app/billing/unlimited', '/acme/billing', true, ALL, { patch: { [ACME]: (d) => ({ ...d, usage: { ...d.usage, unlimited: true } }) } }],
    ['app/account', '/account', true, ALL],
    // Mail to the person's address bounced, or was delayed three times and optional emails paused (Postmark's bounce
    // webhook): the notice names the address, what the receiving server said, and "Send again"
    ['app/account/mail-bounced', '/account', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, mail_hold: { address: d.user.email, state: 'bounced', reason: 'The server responded with a permanent error: 550 5.1.1 mailbox unavailable.', since: '2026-12-13T08:35:41Z' } }) } }],
    ['app/account/mail-paused', '/account', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, mail_hold: { address: d.user.email, state: 'paused', reason: 'Message delayed due to network troubles.', until: '2026-12-20T08:35:41Z' } }) } }],
    // An app connected over OAuth, with no GitHub or GitLab account linked; a request to the team, sent
    ['app/account/connected', '/account', true, ALL, { patch: { '/api/ui/me': (d) => ({ ...d, user: { ...d.user, identities: [] } }) }, answer: { '/api/ui/me/connections': [200, { connections: [{ client_id: 'claude', name: 'Claude', verified: true, connected_at: '2026-11-18T09:00:00Z', last_used_at: '2026-11-20T14:30:00Z' }] }] } }],
    ['app/account/request-sent', '/account/ask', true, ALL, { fill: { 'What do you need from VisualCI?': 'A Bitbucket Pipelines example, please.' }, answer: { 'POST /api/ui/requests': [200, { email: 'ada@example.com' }] }, clicks: ['Send'] }],
    ...cigenShots(ALL),
    // `visualci login`'s approval page: a code waiting (its read answered in the browser, so its minutes left don't
    // follow the server's clock), one approved and one expired; then no code in the link, a code nothing waits for, and
    // one denied
    ['app/device/waiting', '/device?code=BCDF-GHJK', true, ALL, { answer: { '/api/ui/device/BCDF-GHJK': [200, DEVICE_WAITING] } }],
    ['app/device/approved', '/device?code=BCDF-GHJK', true, ALL, { answer: { '/api/ui/device/BCDF-GHJK': [200, { state: 'approved' }] } }],
    ['app/device/expired', '/device?code=BCDF-GHJK', true, ALL, { answer: { '/api/ui/device/BCDF-GHJK': [200, { state: 'expired' }] } }],
    ['app/device/enter', '/device', true, ALL],
    ['app/device/unknown', '/device?code=WXYZ-2345', true, ALL, { answer: { '/api/ui/device/WXYZ-2345': [404, { error: 'not_found' }] } }],
    ['app/device/denied', '/device?code=BCDF-GHJK', true, ALL, { answer: { '/api/ui/device/BCDF-GHJK': [200, { state: 'denied' }] } }],
    // The staff pages: sign-ups (the seed's people) with the waitlist, agents' feedback (one not emailed yet), every
    // email with one that failed; and each list empty
    ['app/staff/signups', '/staff', STAFF_EMAIL, ALL],
    ['app/staff/signups/empty', '/staff', STAFF_EMAIL, ALL, { answer: { '/api/ui/staff/signups': [200, { signups: [], waitlist: { total: 0, signed_up_since: 0, entries: [] } }] } }],
    ['app/staff/feedback', '/staff/feedback', STAFF_EMAIL, ALL],
    ['app/staff/feedback/empty', '/staff/feedback', STAFF_EMAIL, ALL, { answer: { '/api/ui/staff/feedback': [200, { feedback: [] }] } }],
    // The page's layout with two samples, one people can turn off and one they can't: every email has its own snapshot
    // (emails/*.html), and with all of them the page outgrew VisualCI's largest image at 2x (31,462 px tall with #940's)
    ['app/staff/emails', '/staff/emails', STAFF_EMAIL, ALL, { patch: { '/api/ui/staff/emails': (d) => ({ ...d, emails: [d.emails.find((e) => e.can_turn_off), d.emails.find((e) => !e.can_turn_off)], failed: [{ id: 1, kind: 'build_failed', recipient: 'ada@example.com', org: 'acme', attempts: 5, last_error: '550 Mailbox unavailable', created_at: '2026-11-20T13:00:00Z', failed_at: '2026-11-20T14:00:00Z' }] }) } }],
  ]
}
