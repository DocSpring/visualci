import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { siteUrl } from '../lib/hosts'
import { ApiError, del, get, patch, post, request } from './client'
import { useLive } from './live'
import { checkedOrg, checkedSetup } from './setup'
import type {
  EmailPreview,
  FailedEmail,
  Notifications,
  Token,
  Anchor,
  Thread,
  Changeset,
  Member,
  Role,
  BuildData,
  BuildSummary,
  Me,
  Org,
  PlansData,
  ProjectData,
  ProjectSettings,
  Providers,
  InstallationSetUp,
  RepositoryImport,
  GithubSync,
  RepositoryPicker,
  Setup,
  Signup,
  Waitlist,
  SnapshotData,
  StaffFeedback,
} from './types'

const enc = encodeURIComponent
const orgPath = (org: string) => `/api/ui/orgs/${enc(org)}`
const projectPath = (org: string, project: string) => `${orgPath(org)}/projects/${enc(project)}`
const buildPath = (org: string, project: string, n: number) => `${projectPath(org, project)}/builds/${n}`

export const keys = {
  me: ['me'] as const,
  providers: ['providers'] as const,
  org: (org: string) => ['org', org] as const,
  project: (org: string, project: string) => ['project', org, project] as const,
  build: (org: string, project: string, n: number) => ['build', org, project, n] as const,
  snapshot: (org: string, project: string, n: number, id: string) => ['snapshot', org, project, n, id] as const,
  plans: ['plans'] as const,
  userTokens: ['user-tokens'] as const,
}

/** The signed-in user, or null when signed out (401). */
export function useStaffFeedback() {
  return useQuery({
    queryKey: ['staff', 'feedback'],
    queryFn: () => get<{ feedback: StaffFeedback[] }>('/api/ui/staff/feedback'),
  })
}

export function useMe() {
  return useQuery({
    queryKey: keys.me,
    queryFn: async () => {
      try {
        return await get<Me>('/api/ui/me')
      } catch (e) {
        if (e instanceof ApiError && e.status === 401) return null
        throw e
      }
    },
    staleTime: 60_000,
  })
}

export function useProviders(enabled = true) {
  return useQuery({
    queryKey: keys.providers,
    queryFn: () => get<Providers>('/auth/providers'),
    staleTime: Infinity,
    enabled,
  })
}

export function useOrg(org: string) {
  return useQuery({
    queryKey: keys.org(org),
    queryFn: () => get<Org>(orgPath(org)).then(checkedOrg),
    // The checklist's offers wait for the listing after a GitHub sign-in: asked again every second until it's in
    refetchInterval: (q) => (q.state.data?.setup?.github_sync === 'syncing' ? SYNC_POLL : false),
  })
}

const live = (state: string | undefined) => state === 'receiving' || state === 'processing'
// While a stream is open, an in-progress build is still read now and then, in case the stream stopped hearing.
const STREAM_BACKSTOP = 60_000

// Each page's live stream: the same path under /api/ui/live.
const livePath = (path: string) => path.replace(/^\/api\/ui\//, '/api/ui/live/')

export function useProject(org: string, project: string, options: { enabled?: boolean } = {}) {
  const enabled = options.enabled ?? true
  // The project's stream says when its builds change; without one, poll while a build is in progress.
  const streaming = useLive(enabled ? livePath(projectPath(org, project)) : null, [keys.project(org, project)])
  return useQuery({
    enabled,
    queryKey: keys.project(org, project),
    queryFn: () => get<ProjectData>(projectPath(org, project)),
    refetchInterval: (q) =>
      q.state.data?.builds.some((b) => live(b.state)) ? (streaming ? STREAM_BACKSTOP : 4000) : false,
  })
}

// Presigned image URLs last an hour: refetch well before that.
const IMAGE_URL_TTL = 45 * 60_000

export function useBuild(org: string, project: string, n: number) {
  // The build's stream says when it, its snapshots or its pull request's changes change; without one, poll while
  // it's in progress.
  const streaming = useLive(livePath(buildPath(org, project, n)), [
    keys.build(org, project, n),
    ['snapshot', org, project, n],
    ['pull', org, project],
  ])
  return useQuery({
    queryKey: keys.build(org, project, n),
    queryFn: () => get<BuildData>(buildPath(org, project, n)),
    staleTime: 30_000,
    refetchInterval: (q) => (live(q.state.data?.build.state) ? (streaming ? STREAM_BACKSTOP : 3000) : IMAGE_URL_TTL),
  })
}

/** Everything a pull request changes, across all its builds, against the baseline it forked from. */
export function usePrChangeset(org: string, project: string, n: number) {
  return useQuery({
    queryKey: ['pull', org, project, n] as const,
    queryFn: () => get<Changeset>(`${projectPath(org, project)}/pulls/${n}`),
    staleTime: 30_000,
  })
}

/** A snapshot's comparison. `full` asks for text diffs with every line, not just the lines around each change. */
export function useSnapshot(org: string, project: string, n: number, id: string, full = false, previous = false) {
  const params = [full && 'context=all', previous && 'against=previous'].filter(Boolean).join('&')
  return useQuery({
    queryKey: [...keys.snapshot(org, project, n, id), full ? 'full' : 'folded', previous ? 'previous' : 'baseline'],
    queryFn: () => get<SnapshotData>(`${buildPath(org, project, n)}/snapshots/${enc(id)}${params ? `?${params}` : ''}`),
    // Switching between folded and full keeps the folded diff on screen until the full one arrives.
    placeholderData: (previous, query) => (query?.queryKey[4] === id ? previous : undefined),
    staleTime: 5 * 60_000,
    refetchInterval: IMAGE_URL_TTL,
  })
}

export function usePlans() {
  return useQuery({ queryKey: keys.plans, queryFn: () => get<PlansData>('/api/ui/billing/plans'), staleTime: 300_000 })
}

export function useDevLogin() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (email: string) => post('/auth/dev-login', { email }),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.me }),
  })
}

export function useLogout() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: () => post('/auth/logout'),
    // A full navigation to the site (clearing the cache alone left the page on screen until a refresh, since the
    // mounted queries kept their old data). On visualci.com that's visualci.com itself, never the app's `/`.
    onSuccess: () => {
      qc.setQueryData(keys.me, null)
      qc.clear()
      window.location.assign(siteUrl('/'))
    },
  })
}

/** Accept or decline an invitation for the signed-in person; either way it leaves their list. */
export function useInvitationAnswer() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { id: string; answer: 'accept' | 'decline' }) =>
      post<{ slug?: string }>(`/api/ui/invitations/${enc(v.id)}/${v.answer}`, {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.me }),
  })
}

export function useCreateOrg() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { slug: string; name: string }) => post<{ slug: string }>('/api/ui/orgs', v),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.me }),
  })
}

export function useCreateProject(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { slug: string; name: string }) => post<{ slug: string }>(`${orgPath(org)}/projects`, v),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.org(org) }),
  })
}

export function useUpdateProject(org: string, project: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: Partial<ProjectSettings> & { forge_token?: string; dismiss_notice?: boolean; move_link?: boolean }) =>
      patch<ProjectSettings>(projectPath(org, project), v),
    onSuccess: (settings) => {
      qc.setQueryData<ProjectData>(keys.project(org, project), (d) => (d ? { ...d, project: settings } : d))
      qc.invalidateQueries({ queryKey: keys.org(org) })
    },
  })
}

/** Delete the project (admins), with its name typed to confirm. The caller leaves its page, then drops it from the cache. */
export function useDeleteProject(org: string, project: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (confirm: string) => del<{ deleted: string }>(projectPath(org, project), { confirm }),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: keys.org(org) })
      qc.invalidateQueries({ queryKey: keys.me })
    },
  })
}

/** Have VisualCI's GitLab bot add the project's webhook (it must be a Maintainer). */
export function useAddGitlabWebhook(org: string, project: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: () => post<ProjectSettings>(`${projectPath(org, project)}/gitlab-webhook`, {}),
    onSuccess: (settings) => {
      qc.setQueryData<ProjectData>(keys.project(org, project), (d) => (d ? { ...d, project: settings } : d))
    },
  })
}

/** Add (or update) a self-managed GitLab instance, or remove one. */
export function useGitlabInstances(org: string) {
  const qc = useQueryClient()
  const refresh = () => qc.invalidateQueries({ queryKey: keys.org(org) })
  return {
    add: useMutation({
      mutationFn: (v: { base_url: string; client_id: string; client_secret: string }) =>
        post(`${orgPath(org)}/gitlab-instances`, v),
      onSuccess: refresh,
    }),
    remove: useMutation({
      mutationFn: (id: string) => del(`${orgPath(org)}/gitlab-instances/${encodeURIComponent(id)}`),
      onSuccess: refresh,
    }),
  }
}

export function useInvite(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { invitee: string; role: Role }) => post(`${orgPath(org)}/invitations`, v),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.org(org) }),
  })
}

export function useWithdrawInvitation(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (id: string) => del(`${orgPath(org)}/invitations/${enc(id)}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.org(org) }),
  })
}

export function useUpdateMember(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { id: string; role: Role }) =>
      patch<{ members: Member[] }>(`${orgPath(org)}/members/${enc(v.id)}`, { role: v.role }),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.org(org) }),
  })
}

export function useRemoveMember(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (id: string) => del(`${orgPath(org)}/members/${enc(id)}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.org(org) }),
  })
}

export function useCreateToken(org: string, project: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (name: string) => post<{ token: string }>(`${projectPath(org, project)}/tokens`, { name }),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.project(org, project) }),
  })
}

export function useDeleteToken(org: string, project: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (id: number) => del(`${projectPath(org, project)}/tokens/${id}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.project(org, project) }),
  })
}

/** Every review action answers with the build's new summary; refresh what shows it. */
function useBuildAction<V>(org: string, project: string, n: number, fn: (v: V) => Promise<BuildSummary>) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: fn,
    onSuccess: () =>
      Promise.all([
        qc.invalidateQueries({ queryKey: keys.build(org, project, n) }),
        qc.invalidateQueries({ queryKey: ['snapshot', org, project, n] }),
        qc.invalidateQueries({ queryKey: keys.project(org, project) }),
        qc.invalidateQueries({ queryKey: keys.org(org) }),
      ]),
  })
}

export function useReview(org: string, project: string, n: number) {
  return useBuildAction(org, project, n, (v: { action: 'approve' | 'reject'; snapshot_ids?: string[]; only?: 'added' | 'changed' | 'matching'; note?: string }) =>
    post<BuildSummary>(`${buildPath(org, project, n)}/review`, v),
  )
}

/** A bulk download of a build's images (sc-8869), as the API answers it. */
export type Download = {
  id: string
  state: 'pending' | 'building' | 'ready' | 'failed'
  url: string | null
  files: number | null
  bytes: number | null
  error: string | null
  /** While it builds: files written so far, of `total` (null while the server counts them). */
  progress?: { files: number; total: number | null } | null
}

/**
 * Ask for a tar.zst of the build's changed images and wait for the server to build it (it reuses one of the last
 * hour): resolves with the ready download, whose `url` lasts an hour.
 */
export function useDownload(org: string, project: string, n: number, onProgress?: (d: Download) => void) {
  return useMutation({
    mutationFn: async () => {
      let d = await post<Download>(`${buildPath(org, project, n)}/downloads`, { state: 'changed' })
      // The server's job may take up to 15 minutes on a very large build.
      const deadline = Date.now() + 15 * 60_000
      while (d.state === 'pending' || d.state === 'building') {
        onProgress?.(d)
        if (Date.now() > deadline) throw new Error('The archive is taking a while: try again in a few minutes.')
        await new Promise((r) => setTimeout(r, 2000))
        d = await get<Download>(`${projectPath(org, project)}/downloads/${enc(d.id)}`)
      }
      if (d.state === 'failed' || !d.url) throw new Error(d.error ?? 'Building the archive failed.')
      return d
    },
  })
}

/** Comments on a snapshot: start a thread or reply, resolve, delete. Each refreshes the snapshot. */
export function useComments(org: string, project: string, n: number, snapshotId: string) {
  const qc = useQueryClient()
  const refresh = () => qc.invalidateQueries({ queryKey: keys.snapshot(org, project, n, snapshotId) })
  const send = useMutation({
    mutationFn: (v: { thread?: string; page?: number | null; side?: 'base' | 'head'; anchor?: Anchor; body: string }) =>
      post<{ threads: Thread[] }>(`${buildPath(org, project, n)}/snapshots/${enc(snapshotId)}/comments`, v),
    onSuccess: refresh,
  })
  const resolve = useMutation({
    mutationFn: (v: { thread: string; resolved: boolean }) =>
      post(`${projectPath(org, project)}/threads/${enc(v.thread)}/resolve`, { resolved: v.resolved }),
    onSuccess: refresh,
  })
  const remove = useMutation({
    mutationFn: (id: string) => del(`${projectPath(org, project)}/comments/${enc(id)}`),
    onSuccess: refresh,
  })
  return { send, resolve, remove }
}

export function usePageAction(org: string, project: string, n: number) {
  return useBuildAction(org, project, n, (v: { snapshotId: string; position: number; action: 'variant' | 'ignore' }) =>
    post<BuildSummary>(`${buildPath(org, project, n)}/snapshots/${enc(v.snapshotId)}/pages/${v.position}/${v.action}`),
  )
}

/** Stripe Checkout for a plan: the browser goes to Stripe and comes back to the billing page. */
export function useCheckout(org: string) {
  return useMutation({
    mutationFn: (plan: string) => post<{ url: string }>(`${orgPath(org)}/billing/checkout`, { plan }),
    onSuccess: ({ url }) => window.location.assign(url),
  })
}

/** Stripe Checkout for credit packs (Team only). */
export function useBuyPacks(org: string) {
  return useMutation({
    mutationFn: (packs: number) => post<{ url: string }>(`${orgPath(org)}/billing/packs`, { packs }),
    onSuccess: ({ url }) => window.location.assign(url),
  })
}

/** How many packs automatic reloads may buy in a month (0 turns them off). */
export function useSetAutoReload(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (packs: number) => request('PUT', `${orgPath(org)}/billing/auto-reload`, { packs }),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.org(org) }),
  })
}

/** Stripe's customer portal: the card, invoices, cancelling. */
export function useBillingPortal(org: string) {
  return useMutation({
    mutationFn: () => post<{ url: string }>(`${orgPath(org)}/billing/portal`, {}),
    onSuccess: ({ url }) => window.location.assign(url),
  })
}

/** The signed-in user's personal access tokens (`vcu_...`), for the MCP server and scripts. */
export function useUserTokens() {
  return useQuery({ queryKey: keys.userTokens, queryFn: () => get<{ tokens: Token[] }>('/api/ui/me/tokens') })
}

export function useCreateUserToken() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (name: string) => post<{ token: string }>('/api/ui/me/tokens', { name }),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.userTokens }),
  })
}

export function useDeleteUserToken() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (id: number) => del(`/api/ui/me/tokens/${id}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.userTokens }),
  })
}

/** An MCP client connected to the signed-in user with OAuth. */
export type Connection = {
  client_id: string
  name: string
  verified: boolean
  connected_at: string
  last_used_at: string | null
}

export function useConnections() {
  return useQuery({
    queryKey: ['connections'],
    queryFn: () => get<{ connections: Connection[] }>('/api/ui/me/connections'),
  })
}

export function useDisconnect() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (clientId: string) => del(`/api/ui/me/connections?client_id=${encodeURIComponent(clientId)}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['connections'] }),
  })
}

export function useStaffEmails() {
  return useQuery({
    queryKey: ['staff', 'emails'],
    queryFn: () => get<{ emails: EmailPreview[]; failed: FailedEmail[] }>('/api/ui/staff/emails'),
  })
}

/** Retry a failed email, or dismiss it as handled (staff). */
export function useResolveEmail() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (v: { id: number; action: 'retry' | 'dismiss' }) =>
      post(`/api/ui/staff/emails/${v.id}/resolve`, { action: v.action }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['staff', 'emails'] }),
  })
}

/** Turn low-credit warnings or receipt emails on or off for yourself. */
export function useUpdateNotifications() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (n: Partial<Notifications>) => patch<Notifications>('/api/ui/me/notifications', n),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.me }),
  })
}

/** Where an organization's billing emails go (empty: its admins). */
export function useBillingEmail(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (billing_email: string) =>
      request<{ billing_email: string | null }>('PUT', `${orgPath(org)}/billing-email`, { billing_email }),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.org(org) }),
  })
}

export function useStaffSignups() {
  return useQuery({
    queryKey: ['staff', 'signups'],
    queryFn: () => get<{ signups: Signup[]; waitlist: Waitlist }>('/api/ui/staff/signups'),
  })
}

/** Show the setup checklist or hide it, complete or not. */
export function useUpdateSetup(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (shown: boolean) => post<Setup>(`${orgPath(org)}/setup`, { shown }).then((s) => checkedSetup(s, org)),
    // The answer is the checklist as it is now: shown at once, before the page's refetch
    onSuccess: (setup) => {
      qc.setQueryData<Org>(keys.org(org), (o) => (o ? { ...o, setup } : o))
      qc.invalidateQueries({ queryKey: keys.org(org) })
    },
  })
}

export type OrgChange = {
  name?: string
  slug?: string
  project_threshold?: number
  project_comment_when_unchanged?: boolean
}

/** Rename the organization or change its slug, or change the settings new projects start with (admins). */
export function useUpdateOrg(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (change: OrgChange) => patch(orgPath(org), change),
    onSuccess: (_, change) => {
      // A new slug: what was read under the old one is stale (it still answers, through the old slug's redirect)
      if (change.slug && change.slug !== org) qc.removeQueries({ queryKey: keys.org(org) })
      else qc.invalidateQueries({ queryKey: keys.org(org) })
      qc.invalidateQueries({ queryKey: keys.me })
    },
  })
}

/** Leave the organization. */
export function useLeaveOrg(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: () => post(`${orgPath(org)}/leave`, {}),
    onSuccess: () => {
      qc.removeQueries({ queryKey: keys.org(org) })
      qc.invalidateQueries({ queryKey: keys.me })
    },
  })
}

/** Set up an installation of the GitHub App the person can reach ("already installed on X: set it up"). */
export function useSetUpInstallation() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (installationId: string) => post<InstallationSetUp>(`/api/ui/installations/${installationId}/setup`, {}),
    onSuccess: (r) => qc.invalidateQueries({ queryKey: keys.org(r.organization) }),
  })
}

/** A page of the repository picker: what the person can reach through the organization's installations. */
export function useRepositoryPicker(org: string, search: { installation?: string; q?: string; page?: number }) {
  const params = new URLSearchParams()
  if (search.installation) params.set('installation', search.installation)
  if (search.q) params.set('q', search.q)
  if (search.page && search.page > 1) params.set('page', String(search.page))
  const qs = params.toString()
  return useQuery({
    queryKey: ['repositories', org, search.installation ?? '', search.q ?? '', search.page ?? 1],
    queryFn: () => get<RepositoryPicker>(`/api/ui/orgs/${org}/repositories${qs ? `?${qs}` : ''}`),
    placeholderData: (previous) => previous,
    // Asked again every second while the listing after their GitHub sign-in runs
    refetchInterval: (q) => (q.state.data?.sync === 'syncing' ? SYNC_POLL : false),
  })
}

/** How often the picker and the checklist ask again while a GitHub sign-in's listing runs. */
const SYNC_POLL = 1000

/** List what their GitHub sign-in reaches again, after a listing failed. Fails with code `sign_in_again` when the
 * token from their sign-in has expired. */
export function useRetryGithubSync() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: () => post<{ sync: GithubSync }>('/api/ui/github/sync'),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ['repositories'] })
      qc.invalidateQueries({ queryKey: ['org'] })
    },
  })
}

/** Make the chosen repositories into projects, in the background: answers the pick's progress. */
export function useImportRepositories(org: string) {
  return useMutation({
    mutationFn: (repositoryIds: string[]) => post<RepositoryImport>(`/api/ui/orgs/${org}/repositories`, { repository_ids: repositoryIds }),
  })
}

/** A pick's progress, asked again every second and a half until it's finished. */
export function useRepositoryImport(org: string, id: number | null) {
  const qc = useQueryClient()
  return useQuery({
    queryKey: ['repository-import', org, id],
    enabled: id != null,
    queryFn: async () => {
      const r = await get<RepositoryImport>(`/api/ui/orgs/${org}/repository-imports/${id}`)
      if (r.finished) {
        qc.invalidateQueries({ queryKey: keys.org(org) })
        qc.invalidateQueries({ queryKey: ['repositories', org] })
      }
      return r
    },
    refetchInterval: (q) => (q.state.data?.finished ? false : 1500),
  })
}

/** "How did you hear about VisualCI?": an answer, or Skip. */
export function useHeardAbout() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (answer: { source: string; detail?: string } | { skip: true }) => post('/api/ui/me/heard-about', answer),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.me }),
  })
}

/** "What do you need from VisualCI?": the team gets it by email and replies to `email`. */
export function useSendRequest() {
  return useMutation({ mutationFn: (text: string) => post<{ email: string }>('/api/ui/requests', { text }) })
}

export type PaymentMethod = {
  id: string
  type: string
  brand: string | null
  last4: string | null
  exp_month: number | null
  exp_year: number | null
  default: boolean
}

export type Invoice = {
  id: string
  number: string | null
  created: number
  description: string | null
  total: number
  currency: string
  status: 'draft' | 'open' | 'paid' | 'uncollectible' | 'void'
  pdf: string | null
  url: string | null
}

/** The organization's saved payment methods (admins only). */
export function usePaymentMethods(org: string) {
  return useQuery({
    queryKey: ['payment-methods', org],
    queryFn: () => get<{ methods: PaymentMethod[] }>(`${orgPath(org)}/billing/payment-methods`),
  })
}

/** "Add payment method": off to Stripe Checkout (setup mode), which comes back to the tab. */
export function useAddPaymentMethod(org: string) {
  return useMutation({
    mutationFn: () => post<{ url: string }>(`${orgPath(org)}/billing/payment-methods/setup`, {}),
    onSuccess: ({ url }) => window.location.assign(url),
  })
}

export function useMakeDefaultMethod(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (id: string) => post(`${orgPath(org)}/billing/payment-methods/${enc(id)}/default`, {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['payment-methods', org] }),
  })
}

export function useRemoveMethod(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (id: string) => del(`${orgPath(org)}/billing/payment-methods/${enc(id)}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['payment-methods', org] }),
  })
}

/** The organization's Stripe invoices, newest first, 20 a page (Stripe's cursor). */
export function useInvoices(org: string) {
  return useInfiniteQuery({
    queryKey: ['invoices', org],
    initialPageParam: '',
    queryFn: ({ pageParam }) =>
      get<{ invoices: Invoice[]; has_more: boolean }>(
        `${orgPath(org)}/billing/invoices${pageParam ? `?after=${enc(pageParam)}` : ''}`,
      ),
    getNextPageParam: (last) => (last.has_more && last.invoices.length ? last.invoices[last.invoices.length - 1].id : undefined),
  })
}
