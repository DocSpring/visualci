import { useEffect, useRef, type MouseEvent, type ReactNode } from 'react'
import { Link, Outlet, useLocation, useNavigate, useParams } from '@tanstack/react-router'
import { ChatTextIcon, CheckCircleIcon, CreditCardIcon, GearSixIcon, GithubLogoIcon, KeyIcon, LinkIcon, PaperPlaneTiltIcon, SignOutIcon, UsersIcon } from '@phosphor-icons/react'
import { useInvitationAnswer, useLogout, useMe, useProject, useSnapshot } from '../api/hooks'
import { useSnapshotHistory } from '../api/history'
import { errorMessage } from '../api/client'
import { Avatar, Button, Skeleton } from './ui'
import { AppLogo } from './AppLogo'
import { appUrl } from '../lib/hosts'
import { isDemoPath } from '../lib/demo'
import { SignIn } from './SignIn'
import { skeletonFor } from './PageSkeletons'
import { Toaster } from './Toast'
import { ThemeToggle } from './ThemeToggle'
import { useReloadIfStale } from './QueryState'

/** The organization whose billing the menu's Billing link opens: the one on screen, else the last one visited, else
 * the first one this person administers. Only admins get the link (billing is theirs). */
function billingOrg(me: NonNullable<ReturnType<typeof useMe>['data']>, current: string | undefined): string | undefined {
  const admin = (slug: string | null | undefined) =>
    slug ? me.organizations.find((o) => o.slug === slug && o.role === 'admin')?.slug : undefined
  let last: string | null = null
  try {
    last = window.localStorage.getItem('vci-last-org')
  } catch {
    // Storage blocked: fall through.
  }
  return admin(current) ?? admin(last) ?? me.organizations.find((o) => o.role === 'admin')?.slug
}

/** The organization whose settings the menu's Settings link opens: the one on screen, else the last one visited, else
 * the first. Every member sees them; only admins change them. */
function settingsOrg(me: NonNullable<ReturnType<typeof useMe>['data']>, current: string | undefined): string | undefined {
  const mine = (slug: string | null | undefined) => (slug ? me.organizations.find((o) => o.slug === slug)?.slug : undefined)
  let last: string | null = null
  try {
    last = window.localStorage.getItem('vci-last-org')
  } catch {
    // Storage blocked: fall through.
  }
  return mine(current) ?? mine(last) ?? me.organizations[0]?.slug
}

export function UserMenu() {
  const me = useMe().data
  const logout = useLogout()
  const { org: current } = useParams({ strict: false }) as { org?: string }
  useEffect(() => {
    if (!current) return
    try {
      window.localStorage.setItem('vci-last-org', current)
    } catch {
      // Storage blocked: the menu falls back to the first organization.
    }
  }, [current])
  const menu = useRef<HTMLDetailsElement>(null)
  if (!me) return null
  const billing = billingOrg(me, current)
  const settings = settingsOrg(me, current)
  // Any item closes the menu, including a link to the page already open (which doesn't navigate).
  const close = (e: MouseEvent) => {
    if ((e.target as Element).closest('.menu-item')) menu.current?.removeAttribute('open')
  }
  return (
    <details className="menu" ref={menu} onClick={close}>
      <summary aria-label="Account">
        <Avatar name={me.user.name || me.user.email} url={me.user.avatar_url} />
      </summary>
      <div className="menu-panel">
        <div className="menu-who">
          <strong>{me.user.name}</strong>
          <span className="muted">{me.user.login ? `@${me.user.login}` : me.user.email}</span>
        </div>
        {me.organizations.length > 0 && (
          <div className="menu-section">
            {me.organizations.map((o) => (
              <Link key={o.slug} to="/$org" params={{ org: o.slug }} className="menu-item">
                {o.name}
              </Link>
            ))}
            <Link to="/" search={{ all: true }} className="menu-item muted">
              All organizations
            </Link>
          </div>
        )}
        <a href="/github/install/another" className="menu-item">
          <GithubLogoIcon size={15} aria-hidden /> Add a GitHub organization
        </a>
        <Link to="/account" className="menu-item">
          <KeyIcon size={15} aria-hidden /> Account and tokens
        </Link>
        {/* Someone with one sign-in may have an older account under another one: the account page says how to link */}
        {me.user.identities.length === 1 && (
          <Link to="/account" hash="sign-ins" className="menu-item">
            <LinkIcon size={15} aria-hidden /> Link another sign-in
          </Link>
        )}
        {me.cigen_passes && (
          <Link to="/account/cigen" className="menu-item">
            <CheckCircleIcon size={15} aria-hidden /> cigen passes
          </Link>
        )}
        {billing && (
          <Link to="/$org/billing" params={{ org: billing }} className="menu-item">
            <CreditCardIcon size={15} aria-hidden /> Billing
          </Link>
        )}
        {settings && (
          <Link to="/$org/settings" params={{ org: settings }} className="menu-item">
            <GearSixIcon size={15} aria-hidden /> Settings
          </Link>
        )}
        <Link to="/account/ask" className="menu-item">
          <PaperPlaneTiltIcon size={15} aria-hidden /> Ask for something
        </Link>
        {me.staff && (
          <>
            <Link to="/staff" className="menu-item">
              <UsersIcon size={15} aria-hidden /> Sign-ups (staff)
            </Link>
            <Link to="/staff/feedback" className="menu-item">
              <ChatTextIcon size={15} aria-hidden /> Feedback (staff)
            </Link>
          </>
        )}
        <button type="button" className="menu-item" onClick={() => logout.mutate()}>
          <SignOutIcon size={15} aria-hidden /> Sign out
        </button>
      </div>
    </details>
  )
}

function SnapshotCrumb({ org, project, number, id }: { org: string; project: string; number: number; id: string }) {
  const snap = useSnapshot(org, project, number, id).data
  return <span className="crumb-current mono">{snap?.snapshot.name ?? 'Snapshot'}</span>
}

/** On a snapshot's history page: the snapshot, back to it, then History. Its name comes from the history's answer, so
 *  the page doesn't load the snapshot's whole comparison for a name. */
function HistoryCrumbs({ org, project, number, id }: { org: string; project: string; number: number; id: string }) {
  const name = useSnapshotHistory(org, project, number, id).data?.snapshot.name ?? 'Snapshot'
  return (
    <>
      <Link to="/$org/$project/builds/$number/snapshots/$id" params={{ org, project, number, id }} className="mono">
        {name}
      </Link>
      <span className="crumb-sep" aria-hidden>
        /
      </span>
      <span className="crumb-current">History</span>
    </>
  )
}

function Crumbs() {
  const p = useParams({ strict: false }) as { org?: string; project?: string; number?: number; id?: string }
  const history = useLocation().pathname.endsWith('/history')
  const items: ReactNode[] = []
  if (p.org) {
    items.push(
      <Link key="org" to="/$org" params={{ org: p.org }} activeOptions={{ exact: true }}>
        {p.org}
      </Link>,
    )
  }
  if (p.org && p.project && p.project !== undefined) {
    items.push(
      <Link key="project" to="/$org/$project" params={{ org: p.org, project: p.project }} activeOptions={{ exact: true }}>
        {p.project}
      </Link>,
    )
  }
  if (p.org && p.project && p.number !== undefined) {
    items.push(
      <Link
        key="build"
        to="/$org/$project/builds/$number"
        params={{ org: p.org, project: p.project, number: p.number }}
        activeOptions={{ exact: true }}
      >
        #{p.number}
      </Link>,
    )
  }
  if (p.org && p.project && p.number !== undefined && p.id) {
    items.push(
      history ? (
        <HistoryCrumbs key="snap" org={p.org} project={p.project} number={p.number} id={p.id} />
      ) : (
        <SnapshotCrumb key="snap" org={p.org} project={p.project} number={p.number} id={p.id} />
      ),
    )
  }
  if (items.length === 0) return null
  return (
    <nav className="crumbs" aria-label="Breadcrumb">
      {items.map((item, i) => (
        <span key={i} className="crumb">
          <span className="crumb-sep" aria-hidden>
            /
          </span>
          {item}
        </span>
      ))}
    </nav>
  )
}

export function AppShell({ children }: { children: ReactNode }) {
  return (
    <div className="app">
      <header className="topbar">
        <AppLogo />
        <Crumbs />
        <div className="topbar-end">
          <ThemeToggle />
          <UserMenu />
        </div>
      </header>
      {isDemoPath(window.location.pathname) && <DemoBanner />}
      <InvitationsBanner />
      <main className="app-main">{children}</main>
      <Toaster />
    </div>
  )
}

const roleWords: Record<string, string> = { admin: 'an admin', member: 'a member', read: 'a read-only member' }

/** Invitations waiting for the signed-in person: nobody joins an organization without saying so. */
function InvitationsBanner() {
  const me = useMe().data
  const answer = useInvitationAnswer()
  const navigate = useNavigate()
  const invitations = me?.invitations ?? []
  if (!invitations.length) return null
  return (
    <div className="invitations-banner" role="region" aria-label="Invitations">
      {invitations.map((i) => {
        const busy = answer.isPending && answer.variables?.id === i.id
        return (
          <div key={i.id} className="invitation">
            <span>
              {i.invited_by ? <strong>{i.invited_by}</strong> : 'Someone'} invited you to join{' '}
              <strong>{i.organization.name}</strong> as {roleWords[i.role] ?? i.role}.
            </span>
            <span className="invitation-actions">
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                onClick={() => answer.mutate({ id: i.id, answer: 'decline' })}
              >
                Decline
              </Button>
              <Button
                size="sm"
                variant="primary"
                loading={busy && answer.variables?.answer === 'accept'}
                disabled={busy}
                onClick={() =>
                  answer.mutate(
                    { id: i.id, answer: 'accept' },
                    { onSuccess: () => navigate({ to: '/$org', params: { org: i.organization.slug } }) },
                  )
                }
              >
                Accept
              </Button>
            </span>
          </div>
        )
      })}
      {answer.isError && <span className="field-error">{errorMessage(answer.error)}</span>}
    </div>
  )
}

/** On the public demo: what it is, and the way to try it on your own tests. */
function DemoBanner() {
  const { data: me, isPending } = useMe()
  return (
    <div className="demo-banner" role="note">
      <span>
        <strong>VisualCI’s demo.</strong> Read-only, reset every night.
      </span>
      {!me && !isPending && (
        <a href={appUrl(`/auth/github?return_to=${encodeURIComponent('/')}`)} className="btn btn-primary btn-sm">
          Try it on your tests
        </a>
      )}
    </div>
  )
}

/** An organization's own pages, which no project's slug can take. */
const ORG_PAGES = new Set(['billing', 'repositories', 'settings'])

/** Top-level paths that are pages of their own, not organizations. */
const NOT_ORGS = new Set(['account', 'staff', 'device', 'oauth', 'g'])

/** The project a path is in (`/acme/web/builds/3` → acme/web), for letting signed-out visitors see public projects. */
export function projectOfPath(path: string): { org: string; project: string } | null {
  const [org, project] = path.split('/').filter(Boolean)
  if (!org || !project || NOT_ORGS.has(org) || ORG_PAGES.has(project)) return null
  return { org, project }
}

export function AppGate() {
  const me = useMe()
  const path = projectOfPath(window.location.pathname)
  const signedOut = !me.isPending && !me.isError && !me.data
  // Signed out on a project's page: a public project (the demo, an open source project) can be read without an account.
  const probe = useProject(path?.org ?? '', path?.project ?? '', { enabled: signedOut && !!path })
  // The frame first (logo, the address's crumbs, the theme switch) while the page's reads finish: they started with
  // the page itself (index.html), so the page that replaces this skeleton has its data straight away (sc-11292).
  if (me.isPending || (signedOut && path && probe.isPending)) {
    return (
      <AppShell>
        {skeletonFor(location.pathname) ?? (
          <div className="page" aria-busy="true">
            <Skeleton lines={6} />
          </div>
        )}
      </AppShell>
    )
  }
  if (me.isError) {
    return (
      <div className="gate">
        <AppLogo />
        <h1>Couldn’t reach VisualCI</h1>
        <p className="muted">It may be restarting. Try again in a moment.</p>
        <Button variant="secondary" loading={me.isFetching} onClick={() => void me.refetch()}>
          Try again
        </Button>
        <p className="gate-detail muted">{errorMessage(me.error)}</p>
      </div>
    )
  }
  if (!me.data && probe.data?.public) {
    return (
      <AppShell>
        <Outlet />
      </AppShell>
    )
  }
  if (!me.data) {
    return (
      <div className="gate">
        <AppLogo />
        <h1>Sign in to continue</h1>
        <p className="muted">You need to be signed in to see this page.</p>
        <SignIn compact returnTo={window.location.pathname + window.location.search} />
      </div>
    )
  }
  return (
    <AppShell>
      <Outlet />
    </AppShell>
  )
}

export function NotFound() {
  useReloadIfStale()
  return (
    <div className="gate">
      <AppLogo />
      <h1>Page not found</h1>
      <p className="muted">There’s nothing at this address, or you don’t have access to it.</p>
      <Link to="/" className="btn btn-secondary">
        Go to your organizations
      </Link>
    </div>
  )
}
