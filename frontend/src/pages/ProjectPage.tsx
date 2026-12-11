import { useRef, useState } from 'react'
import { Link, getRouteApi, useNavigate } from '@tanstack/react-router'
import { GitBranchIcon, GitPullRequestIcon, TrashIcon } from '@phosphor-icons/react'
import { useQueryClient } from '@tanstack/react-query'
import { keys, useAddGitlabWebhook, useCreateToken, useDeleteProject, useDeleteToken, useProject, useUpdateProject } from '../api/hooks'
import type { BuildSummary, CiMode, ProjectData, ProjectSettings, PublicGallery, Renderer } from '../api/types'
import type { ProjectChange } from '../api/project-settings-types'
import { errorMessage } from '../api/client'
import { ApprovalSettings } from '../components/ApprovalSettings'
import { QueryState } from '../components/QueryState'
import { ProjectSkeleton } from '../components/PageSkeletons'
import { eager, soon } from '../lib/eager'
import { isSetUp, markSetUp } from '../lib/newcomer'
import { Ago, BuildResult, Button, CopyButton, Empty, Field, Help, Pill, StatCounts } from '../components/ui'
import { toast } from '../components/Toast'
import { shortSha, timeAgo } from '../lib/format'
import { PageExceptions } from '../components/PageExceptions'
import { GitlabWaiting } from '../components/GitlabWaiting'
import { Tooltip } from '../components/Tooltip'
import { Select } from '../components/Select'
import { type RuleDraft, toRuleDrafts, toRules } from './ruleDrafts'
import { BranchName } from '../components/BranchName'
import '../components/build-rows.css'
import { ProjectWebhook } from '../components/ProjectWebhook'
import { ReviewReminders } from '../components/ReviewReminders'
import { ReadmeBadges } from '../components/ReadmeBadges'
import { DiffOptionsFields } from '../components/DiffOptionsFields'
import { describeDiffOptions, diffOptionsChange } from '../lib/diffOptions'
import { changeRequestWords } from '../lib/forges'

// A project's CI setup (with the CI docs it quotes) shows only until its first build: out of every page's script,
// its module loading from here on for a newcomer (lib/eager, lib/newcomer), else when a page shows it
const setup = soon(() => import('../components/SetupChecklist'), !isSetUp())
const ProjectCiSetup = eager(setup, (m) => m.ProjectCiSetup)
const ProjectCiSnippet = eager(setup, (m) => m.ProjectCiSnippet)

export type ProjectTab = 'settings' | 'tokens'

const route = getRouteApi('/_app/$org/$project')

export function ProjectPage() {
  const { org, project } = route.useParams()
  const { tab } = route.useSearch()
  const q = useProject(org, project)

  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} skeleton={<ProjectSkeleton tab={tab} />} />
  // A visitor to a public project (the demo) sees its builds only.
  const member = q.data.member !== false
  const { project: p } = q.data
  if (q.data.builds.length > 0) markSetUp()

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>{p.name}</h1>
          <p className="facts">
            <span className="mono">
              {org}/{p.slug}
            </span>
            {q.data.has_documents && (
              <span>
                {RENDERERS.find((r) => r.value === p.renderer)?.label ?? p.renderer} at {p.dpi} dpi
              </span>
            )}
            <span>{describeDiffOptions(p)}</span>
            {p.max_changed && <span>tolerance {p.max_changed}</span>}
            <span>{p.ci_mode} mode</span>
            {p.repository_url && (
              <a href={p.repository_url} target="_blank" rel="noreferrer" className="mono">
                {p.repository_url.replace(/^https:\/\//, '')}
              </a>
            )}
          </p>
        </div>
      </div>

      {q.data.role === 'admin' && p.gitlab_pending_url && <GitlabWaiting org={org} project={project} url={p.gitlab_pending_url} />}
      {member && p.notice && <ProjectNotice org={org} project={project} notice={p.notice} canDismiss={q.data.role === 'admin'} />}

      <nav className="tabs" aria-label="Project sections">
        <Link to="/$org/$project" params={{ org, project }} search={{}} data-active={!tab || undefined}>
          Builds <span className="tab-count">{q.data.builds.length}</span>
        </Link>
        {member && (
          <>
            <Link to="/$org/$project" params={{ org, project }} search={{ tab: 'settings' }} data-active={tab === 'settings' || undefined}>
              Settings
            </Link>
            {/* The tab's "Set up CI" snippet starts loading as the pointer or focus arrives, usually done by the click */}
            <Link
              to="/$org/$project"
              params={{ org, project }}
              search={{ tab: 'tokens' }}
              data-active={tab === 'tokens' || undefined}
              onPointerEnter={() => void setup()}
              onFocus={() => void setup()}
              onTouchStart={() => void setup()}
            >
              Tokens <span className="tab-count">{q.data.tokens.length}</span>
            </Link>
          </>
        )}
      </nav>

      {(!tab || !member) && <Builds org={org} project={project} data={q.data} />}
      {member && tab === 'settings' && (
        <Settings
          org={org}
          project={project}
          settings={p}
          seenInCi={q.data.repository_seen_in_ci}
          canEdit={q.data.role === 'admin'}
          gallery={q.data.gallery}
          gitlabWebhook={q.data.gitlab_webhook ?? null}
        />
      )}
      {member && tab === 'settings' && (
        <PageExceptions org={org} project={project} canRemove={q.data.role !== 'read'} />
      )}
      {member && tab === 'settings' && q.data.role === 'admin' && (
        <ReviewReminders org={org} project={project} on={p.review_reminders} slack={p.slack_webhook} />
      )}
      {member && tab === 'settings' && q.data.role === 'admin' && <ProjectWebhook key={p.webhook?.url ?? ''} org={org} project={project} hook={p.webhook} />}
      {member && tab === 'settings' && q.data.role === 'admin' && <DangerZone org={org} project={project} name={p.name} />}
      {member && tab === 'tokens' && <Tokens org={org} project={project} data={q.data} canEdit={q.data.role === 'admin'} />}
    </div>
  )
}

/** "3 screenshots and 1 PDF are public." */
function publicCount(screenshots: number, pdfs: number): string {
  const parts = [
    screenshots > 0 && `${screenshots} ${screenshots === 1 ? 'screenshot' : 'screenshots'}`,
    pdfs > 0 && `${pdfs} ${pdfs === 1 ? 'PDF' : 'PDFs'}`,
  ].filter(Boolean)
  return `${parts.join(' and ')} ${screenshots + pdfs === 1 ? 'is' : 'are'} public.`
}

/** What the project makes public: the manifest and each screenshot's and PDF's URL. */
function PublicList({ gallery }: { gallery: PublicGallery }) {
  const documents = gallery.documents ?? []
  if (!gallery.enabled) return <p className="hint">The gallery is off: nothing is public.</p>
  if (!gallery.manifest_url)
    return (
      <p className="hint">
        The gallery is on, with nothing in it yet. Add <span className="mono">gallery</span> groups to visualci.yml to
        publish screenshots.{' '}
        <a href="/docs/gallery/">How</a>
      </p>
    )
  return (
    <div className="public-list">
      <p className="hint">
        {publicCount(gallery.items.length, documents.length)} Manifest:{' '}
        <a className="mono" href={gallery.manifest_url} target="_blank" rel="noreferrer">
          {gallery.manifest_url.replace(/^https?:\/\//, '')}
        </a>
      </p>
      {gallery.versions.length > 0 && (
        <p className="hint">
          Versions:{' '}
          {gallery.versions.map((v, i) => (
            <span key={v.key}>
              {i > 0 && ', '}
              <Tooltip content={`The manifest of version ${v.label}: commit ${v.commit.slice(0, 12)}, released ${v.released_at.slice(0, 10)}.`}>
                <a className="mono" href={v.manifest} target="_blank" rel="noreferrer">
                  {v.label}
                </a>
              </Tooltip>
            </span>
          ))}
        </p>
      )}
      <div className="table-wrap">
        <table className="tbl">
          <thead>
            <tr>
              <th>Group</th>
              <th>{documents.length > 0 ? 'File' : 'Screenshot'}</th>
            </tr>
          </thead>
          <tbody>
            {gallery.items.map((i) => (
              <tr key={i.url}>
                <td className="muted">{i.group}</td>
                <td>
                  <a className="mono public-url" href={i.url} target="_blank" rel="noreferrer">
                    {i.name}
                    {i.platform && ` (${i.platform})`}
                  </a>
                </td>
              </tr>
            ))}
            {documents.map((d) => (
              <tr key={d.url}>
                <td className="muted">{d.group}</td>
                <td>
                  <a className="mono public-url" href={d.url} target="_blank" rel="noreferrer">
                    {d.name}
                    {d.platform && ` (${d.platform})`}
                  </a>{' '}
                  <span className="muted">
                    PDF, {d.pages} {d.pages === 1 ? 'page' : 'pages'}
                  </span>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  )
}

/** With a token made (by setup or an agent), the next step is CI's snippet; without one, the agent's prompt first. */
function EmptyProjectSetup({ org, project, hasToken }: { org: string; project: string; hasToken: boolean }) {
  const [manual, setManual] = useState(hasToken)
  return <ProjectCiSetup org={org} project={project} manual={manual} setManual={setManual} hasToken={hasToken} />
}

function BuildRef({ org, project, b }: { org: string; project: string; b: BuildSummary }) {
  return (
    <Link to="/$org/$project/builds/$number" params={{ org, project, number: b.number }} className="cell-link build-ref row-cover">
      <span className="mono build-num">#{b.number}</span>
      {b.name !== 'default' && <span className="mono muted">{b.name}</span>}
    </Link>
  )
}

function Builds({ org, project, data }: { org: string; project: string; data: ProjectData }) {
  if (data.builds.length === 0) {
    // An admin gets the setup checklist's CI step for this project, so linking a repository leads straight on to CI
    const hasToken = data.tokens.length > 0
    return data.role === 'admin' ? (
      <Empty title={hasToken ? 'Waiting for your first CI run' : 'No builds yet'} wide>
        <p className="muted">
          {hasToken
            ? 'Add VisualCI to CI with the token saved as VISUALCI_TOKEN, and each run’s snapshots show up here.'
            : 'Add VisualCI to this project’s CI, and each run’s snapshots show up here.'}
        </p>
        <EmptyProjectSetup org={org} project={project} hasToken={hasToken} />
      </Empty>
    ) : (
      <Empty title="No builds yet">
        <p className="muted">Builds show up here once this project’s CI sends its snapshots to VisualCI.</p>
      </Empty>
    )
  }
  return (
    <div className="table-wrap">
      <table className="tbl build-rows">
        <thead>
          <tr>
            <th>Build</th>
            <th>Branch</th>
            <th>Result</th>
            <th className="hide-sm">Snapshots</th>
            <th className="num">When</th>
          </tr>
        </thead>
        <tbody>
          {data.builds.map((b) => (
            <tr key={b.number} className="row-clickable">
              <td className="bt-title">
                <BuildRef org={org} project={project} b={b} />
              </td>
              <td className="bt-sub">
                <span className="branch">
                  <GitBranchIcon size={14} aria-hidden />
                  <BranchName branch={b.branch} queuedPr={b.queued_pr} />
                  {b.pr_number != null && (
                    <span className="muted mono pr">
                      <GitPullRequestIcon size={13} aria-hidden />
                      {b.pr_number}
                    </span>
                  )}
                  <span className="mono muted sha">{shortSha(b.commit_sha)}</span>
                  {b.mode === 'local' && (
                    <Pill tone="accent" hint="Run from a laptop, not CI. Approving its changes sets the baselines for its branch.">
                      local
                    </Pill>
                  )}
                </span>
              </td>
              <td className="bt-result">
                <BuildResult build={b} />
              </td>
              <td className="hide-sm">
                <StatCounts stats={b.stats} limit={3} />
              </td>
              <td className="num muted nowrap bt-when">
                <Ago at={b.created_at} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}

const ciModes: { value: CiMode; title: string; body: string }[] = [
  { value: 'review', title: 'Review', body: 'CI passes; the GitHub check waits for approval.' },
  { value: 'strict', title: 'Strict', body: 'CI fails until every change is approved.' },
  { value: 'wait', title: 'Wait', body: 'CI waits for an approval or a rejection.' },
]

const RENDERERS: { value: Renderer; label: string }[] = [
  { value: 'pdfbox', label: 'PDFBox' },
  { value: 'mutool', label: 'mutool' },
]

/** An ignore rule as edited: its paths and patterns as text, one per line. */

type Draft = Omit<
  ProjectSettings,
  | 'forge'
  | 'forge_app_installed'
  | 'forge_webhook_at'
  | 'ignore_rules'
  | 'webhook'
  | 'review_reminders'
  | 'slack_webhook'
  | 'repository_public'
  | 'public'
  | 'open_source'
  | 'open_source_note'
  | 'open_source_pool'
  | 'open_source_withdrawn'
  | 'notice'
  | 'cant_approve'
  | 'approvers'
> & { rules: RuleDraft[]; cant_approve_text: string; approvers_text: string }

const lines = (text: string) =>
  text
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)

const toDraft = (s: ProjectSettings): Draft => ({
  slug: s.slug,
  name: s.name,
  repository_url: s.repository_url,
  default_branch: s.default_branch,
  ci_mode: s.ci_mode,
  renderer: s.renderer,
  dpi: s.dpi,
  threshold: s.threshold,
  max_changed: s.max_changed ?? '',
  ignore_anti_aliasing: s.ignore_anti_aliasing,
  gallery_enabled: s.gallery_enabled,
  tokens_can_approve: s.tokens_can_approve,
  approvers_mode: s.approvers_mode,
  cant_approve_text: s.cant_approve.join('\n'),
  approvers_text: s.approvers.join('\n'),
  comment_when_unchanged: s.comment_when_unchanged,
  receive_timeout_minutes: s.receive_timeout_minutes,
  rules: toRuleDrafts(s.ignore_rules),
})


/** A GitLab project's webhook: working (a verified delivery, or VisualCI added it), or how to add it. Without it,
 * merged merge requests don't carry their approvals to the target branch. */
function GitlabWebhook({
  org,
  project,
  hook,
  at,
  canEdit,
  viaToken,
}: {
  org: string
  project: string
  hook: { url: string; secret: string | null }
  at: string | null
  canEdit: boolean
  /** A project on the organization's own GitLab, reached with its access token rather than VisualCI's bot. */
  viaToken: boolean
}) {
  const add = useAddGitlabWebhook(org, project)
  return (
    <fieldset className="settings-group">
      {/* Its own heading, apart from the outgoing Webhook section below */}
      <legend>
        GitLab webhook{' '}
        <Help label="About the GitLab webhook">
          VisualCI’s webhook lets merged merge requests carry their approvals to the target branch.
        </Help>
      </legend>
      {at ? <p className="hint">Set up, last confirmed {timeAgo(at)}.</p> : <WebhookSteps hook={hook} />}
      {!at && canEdit && (
        <p className="hint">
          {viaToken
            ? 'Or give the access token the Maintainer role, and VisualCI adds it: '
            : 'Or make @visualci a Maintainer of the project, and VisualCI adds it: '}
          <Button type="button" size="sm" variant="secondary" loading={add.isPending} onClick={() => add.mutate()}>
            Set it up for me
          </Button>
        </p>
      )}
      {add.isError && <p className="field-error">{errorMessage(add.error)}</p>}
    </fieldset>
  )
}

/** Where to add the GitLab webhook by hand, and what to fill in. */
function WebhookSteps({ hook }: { hook: { url: string; secret: string | null } }) {
  return (
    <div className="webhook-setup">
      <p className="hint">
        In GitLab: <strong>Settings → Webhooks → Add new webhook</strong>
      </p>
      <dl className="kv">
        <dt>URL</dt>
        <dd>
          <code className="mono">{hook.url}</code> <CopyButton text={hook.url} />
        </dd>
        <dt>Secret token</dt>
        <dd>
          {hook.secret ? (
            <>
              <code className="mono">{hook.secret}</code> <CopyButton text={hook.secret} />
            </>
          ) : (
            <span className="muted">An admin of this project can see it.</span>
          )}
        </dd>
        <dt>Trigger</dt>
        <dd>Merge request events and push events</dd>
      </dl>
    </div>
  )
}

/** A change VisualCI made to the project on its own, until an admin dismisses it. */
function ProjectNotice({ org, project, notice, canDismiss }: { org: string; project: string; notice: string; canDismiss: boolean }) {
  const update = useUpdateProject(org, project)
  return (
    <div className="notice project-notice" role="status">
      <span>{notice}</span>
      {canDismiss && (
        <Button size="sm" variant="ghost" loading={update.isPending} onClick={() => update.mutate({ dismiss_notice: true })}>
          Dismiss
        </Button>
      )}
    </div>
  )
}

/** What the open source credits mean for this project, when it's open source: nothing otherwise. A project is public
 * exactly when its repository is (sc-12351), so an open source one is always public. */
function openSourceLine(s: ProjectSettings) {
  if (!s.open_source || !s.public || s.open_source_withdrawn) return null
  return 'Free open source credits'
}

function Settings({
  org,
  project,
  settings,
  seenInCi,
  canEdit,
  gallery,
  gitlabWebhook,
}: {
  org: string
  project: string
  settings: ProjectSettings
  seenInCi: string | null
  canEdit: boolean
  gallery: PublicGallery
  gitlabWebhook: { url: string; secret: string | null } | null
}) {
  const onGitlab = (draft_: Draft) => /^(https:\/\/)?(www\.)?gitlab\.com\//.test(draft_.repository_url ?? '')
  // A project on the organization's own GitLab: anything that isn't github.com or gitlab.com links with a token.
  const selfManaged = (draft_: Draft) =>
    /^https?:\/\//.test(draft_.repository_url ?? '') && !/^https?:\/\/(www\.)?(github|gitlab)\.com\//.test(draft_.repository_url ?? '')
  const [token, setToken] = useState('')
  const update = useUpdateProject(org, project)
  const navigate = useNavigate()
  const [draft, setDraft] = useState<Draft>(() => toDraft(settings))
  const [saved, setSaved] = useState(false)
  // Saved settings from the server replace the draft: set while rendering, so there's no render with the old draft.
  const [loaded, setLoaded] = useState(settings)
  if (loaded !== settings) {
    setLoaded(settings)
    setDraft(toDraft(settings))
  }

  const original = toDraft(settings)
  const { rules: _rules, cant_approve_text: _cant, approvers_text: _approvers, ...fields } = Object.fromEntries(
    (Object.keys(draft) as (keyof Draft)[]).filter((k) => draft[k] !== original[k]).map((k) => [k, draft[k]]),
  ) as Partial<Draft>
  // The threshold and anti-aliasing setting go together: both values, or back to the default for each kind
  delete fields.threshold
  delete fields.ignore_anti_aliasing
  const diffOptions = diffOptionsChange(draft, original) ?? {}
  const rulesChanged = JSON.stringify(toRules(draft.rules)) !== JSON.stringify(toRules(original.rules))
  // An empty repository URL unlinks the project (the server reads null as "unchanged").
  if ('repository_url' in fields && !fields.repository_url) fields.repository_url = ''
  // A new access token relinks the repository with it, even when the URL is the same.
  const withToken = token.trim() && selfManaged(draft) ? { repository_url: draft.repository_url ?? '', forge_token: token.trim() } : {}
  // The lists go whole, and only when they changed.
  const lists: Pick<Partial<ProjectSettings>, 'cant_approve' | 'approvers'> = {}
  if (lines(draft.cant_approve_text).join() !== lines(original.cant_approve_text).join()) lists.cant_approve = lines(draft.cant_approve_text)
  if (lines(draft.approvers_text).join() !== lines(original.approvers_text).join()) lists.approvers = lines(draft.approvers_text)
  const changes: ProjectChange = rulesChanged
    ? { ...fields, ...diffOptions, ...withToken, ...lists, ignore_rules: toRules(draft.rules) }
    : { ...fields, ...diffOptions, ...withToken, ...lists }
  const dirty = Object.keys(fields).length > 0 || Object.keys(diffOptions).length > 0 || Object.keys(lists).length > 0 || rulesChanged || 'forge_token' in withToken
  const set = <K extends keyof Draft>(k: K, v: Draft[K]) => {
    setSaved(false)
    setDraft((d) => ({ ...d, [k]: v }))
  }
  const setRule = (i: number, k: 'snapshots' | 'json_paths' | 'text_patterns', v: string) =>
    set(
      'rules',
      draft.rules.map((r, j) => (j === i ? { ...r, [k]: v } : r)),
    )

  const saveCallbacks = {
    onSuccess: (s: ProjectSettings) => {
      setSaved(true)
      setToken('')
      if (s.slug !== project) {
        navigate({ to: '/$org/$project', params: { org, project: s.slug }, search: { tab: 'settings' }, replace: true })
      }
    },
  }
  // Another organization has the repository linked: its maintainer can move the link here (sc-8728).
  const linkedElsewhere = update.isError && errorMessage(update.error).includes('belongs to one organization')

  return (
    <form
      className="settings"
      onSubmit={(e) => {
        e.preventDefault()
        update.mutate(changes, saveCallbacks)
      }}
    >
      {!canEdit && <p className="hint">Only the organization’s admins can change these settings.</p>}
      <fieldset className="settings-group" disabled={!canEdit}>
        <legend>Project</legend>
        <Field label="Name" htmlFor="s-name">
          <input id="s-name" className="input" required value={draft.name} onChange={(e) => set('name', e.target.value)} />
        </Field>
        <Field
          label="Slug"
          htmlFor="s-slug"
          hint="Renaming keeps its builds and tokens; the old address stops working."
        >
          <input
            id="s-slug"
            className="input mono"
            required
            pattern="[a-z0-9-]{1,60}"
            value={draft.slug}
            onChange={(e) => set('slug', e.target.value.trim().toLowerCase())}
          />
        </Field>
        <Field label="Default branch" htmlFor="s-branch" hint="Approved builds here are the baseline for other branches.">
          <input
            id="s-branch"
            className="input mono"
            required
            value={draft.default_branch}
            onChange={(e) => set('default_branch', e.target.value)}
          />
        </Field>
        <Field
          label="Repository"
          htmlFor="s-repo"
          hint={
            onGitlab(draft)
              ? settings.forge_app_installed && settings.forge === 'gitlab'
                ? 'VisualCI’s bot is a member: merge requests get a VisualCI status and comment, and people’s access to this organization follows their role on the project.'
                : 'Linking needs @visualci invited to the project as a Developer (Maintainer adds its webhook), and you as its Maintainer or Owner.'
              : settings.forge_app_installed
                ? 'The VisualCI GitHub App is installed: pull requests get a check, and people’s access to this organization follows their permission on the repository.'
                : 'Linking needs the VisualCI GitHub App installed on the repository, and you to be its admin or maintainer on GitHub.'
          }
        >
          <input
            id="s-repo"
            className="input mono"
            placeholder="https://github.com/owner/repo or https://gitlab.com/group/project"
            value={draft.repository_url ?? ''}
            onChange={(e) => set('repository_url', e.target.value.trim() || null)}
          />
          {!settings.repository_url && seenInCi && draft.repository_url !== seenInCi && (
            <p className="hint">
              CI builds come from <span className="mono">{seenInCi.replace(/^https:\/\//, '')}</span>.{' '}
              <Button type="button" size="sm" variant="ghost" onClick={() => set('repository_url', seenInCi)}>
                Use it
              </Button>
            </p>
          )}
        </Field>
        {selfManaged(draft) && (
          <Field
            label="Access token"
            htmlFor="s-token"
            hint={
              settings.forge_app_installed && settings.repository_url === draft.repository_url
                ? `Linked with a token${settings.forge_token_expires_on ? ` that expires on ${settings.forge_token_expires_on}` : ''}. Paste a new one to replace it; VisualCI never shows it again.`
                : 'A project or group access token from your GitLab: the api scope only, and the Developer role (Maintainer lets VisualCI add its webhook). Stored encrypted.'
            }
          >
            <input
              id="s-token"
              className="input mono"
              type="password"
              autoComplete="off"
              placeholder="glpat-…"
              value={token}
              onChange={(e) => {
                setSaved(false)
                setToken(e.target.value)
              }}
            />
          </Field>
        )}
      </fieldset>

      {gitlabWebhook && settings.forge === 'gitlab' && (
        <GitlabWebhook
          org={org}
          project={project}
          hook={gitlabWebhook}
          at={settings.forge_webhook_at}
          canEdit={canEdit}
          viaToken={selfManaged(toDraft(settings))}
        />
      )}

      <ApprovalSettings
        mode={draft.approvers_mode}
        cantApprove={draft.cant_approve_text}
        approvers={draft.approvers_text}
        tokensCanApprove={draft.tokens_can_approve}
        canEdit={canEdit}
        onChange={(c) => {
          setSaved(false)
          setDraft((d) => ({ ...d, ...c }))
        }}
      />

      <fieldset className="settings-group" disabled={!canEdit}>
        <legend>CI behaviour</legend>
        <div className="radio-cards" role="radiogroup" aria-label="CI mode">
          {ciModes.map((m) => (
            <label key={m.value} className="radio-card" data-checked={draft.ci_mode === m.value || undefined}>
              <input
                type="radio"
                name="ci_mode"
                value={m.value}
                checked={draft.ci_mode === m.value}
                onChange={() => set('ci_mode', m.value)}
              />
              <strong>
                {m.title} <Help label={`About ${m.title}`}>{m.body}</Help>
              </strong>
            </label>
          ))}
        </div>
        <label className="check">
          <input
            type="checkbox"
            checked={draft.comment_when_unchanged}
            onChange={(e) => set('comment_when_unchanged', e.target.checked)}
          />
          <span>
            <strong>Comment on {changeRequestWords(settings.forge).many} when nothing changed</strong>
          </span>
        </label>
        <Field
          label="Receive timeout (minutes)"
          htmlFor="s-receive-timeout"
          hint="10 to 360. A CI build with no upload for this long (counted from its last one, or from its creation before the first; visualci test keeps its build open while the tests run) is closed as timed out: its job most likely stopped before finalizing."
        >
          <input
            id="s-receive-timeout"
            className="input mono"
            type="number"
            min={10}
            max={360}
            required
            value={draft.receive_timeout_minutes}
            onChange={(e) => set('receive_timeout_minutes', Number(e.target.value))}
          />
        </Field>
      </fieldset>

      <fieldset className="settings-group" disabled={!canEdit}>
        <legend>Rendering and diffs</legend>
        <div className="field-pair">
          <Field label="PDF renderer" htmlFor="s-renderer">
            <Select
              id="s-renderer"
              value={draft.renderer}
              options={RENDERERS}
              onValueChange={(renderer) => set('renderer', renderer)}
            />
          </Field>
          <Field label="DPI" htmlFor="s-dpi" hint="36 to 600. Changing it redraws every page.">
            <input
              id="s-dpi"
              className="input mono"
              type="number"
              min={36}
              max={600}
              required
              value={draft.dpi}
              onChange={(e) => set('dpi', Number(e.target.value))}
            />
          </Field>
        </div>
        <DiffOptionsFields
          id="s"
          value={draft}
          onChange={(v) => {
            set('threshold', v.threshold)
            set('ignore_anti_aliasing', v.ignore_anti_aliasing)
          }}
        />
        <Field
          label="Tolerance"
          htmlFor="s-max-changed"
          hint="Leave empty to count every changed pixel. Pages within it show as within tolerance, never hidden; a page that changes size always counts."
        >
          <input
            id="s-max-changed"
            className="input mono input-short"
            placeholder="200px or 0.5%"
            pattern="\s*(\d+\s*px|\d+(\.\d+)?\s*%)\s*"
            title="A pixel count like 200px, or a percentage of the page like 0.5%"
            value={draft.max_changed ?? ''}
            onChange={(e) => set('max_changed', e.target.value)}
          />
        </Field>
      </fieldset>

      {settings.repository_url && (
        <fieldset className="settings-group">
          <legend>
            Visibility{' '}
            <Help label="About public projects">
              A project is public exactly when its repository is: anyone can see its builds, diffs and{' '}
              {changeRequestWords(settings.forge).many}. Settings, tokens and reviewing stay with your organization.
            </Help>
          </legend>
          <p>{settings.public ? 'Public, like its repository' : 'Private, like its repository'}</p>
          {openSourceLine(settings) && (
            <p className="hint">
              {openSourceLine(settings)}{' '}
              <Help label="About open source credits">
                Public with an OSI-approved licence ({settings.open_source_note?.replace(/^Public, |\.$/g, '')}), so
                builds use 1,000,000 free open source credits a month first.
              </Help>
            </p>
          )}
        </fieldset>
      )}

      <fieldset className="settings-group" disabled={!canEdit}>
        <legend>
          Public gallery{' '}
          <Help label="About the public gallery">
            Screenshots that visualci.yml’s gallery groups include are served at public URLs, always in their approved
            version on the default branch.
          </Help>
        </legend>
        <label className="check">
          <input
            type="checkbox"
            checked={draft.gallery_enabled}
            onChange={(e) => set('gallery_enabled', e.target.checked)}
          />
          <span>
            <strong>Publish the gallery</strong>
          </span>
        </label>
        <PublicList gallery={gallery} />
      </fieldset>

      {settings.public && <ReadmeBadges org={org} project={settings.slug} />}

      <fieldset className="settings-group" disabled={!canEdit}>
        <legend>
          Ignore rules{' '}
          <Help>Matches become [ignored] before text is compared. A visualci.yml with ignore replaces these.</Help>
        </legend>
        {draft.rules.map((rule, i) => (
          <div className="ignore-rule" key={i}>
            <div className="ignore-rule-head">
              <Field
                label="Snapshots"
                htmlFor={`s-rule-${i}-snapshots`}
                hint="A glob over snapshot names, such as api/** or ** for all."
              >
                <input
                  id={`s-rule-${i}-snapshots`}
                  className="input mono"
                  spellCheck={false}
                  placeholder="api/**"
                  required
                  value={rule.snapshots}
                  onChange={(e) => setRule(i, 'snapshots', e.target.value)}
                />
              </Field>
              <Button
                variant="ghost"
                size="sm"
                aria-label={`Remove rule ${i + 1}`}
                onClick={() =>
                  set(
                    'rules',
                    draft.rules.filter((_, j) => j !== i),
                  )
                }
              >
                Remove
              </Button>
            </div>
            <div className="field-pair">
              <Field
                label="JSON paths"
                htmlFor={`s-rule-${i}-json`}
                hint="One per line, such as $.generated_at."
              >
                <textarea
                  id={`s-rule-${i}-json`}
                  className="input mono"
                  rows={3}
                  spellCheck={false}
                  placeholder={'$.generated_at\n$.items[*].id'}
                  value={rule.json_paths}
                  onChange={(e) => setRule(i, 'json_paths', e.target.value)}
                />
              </Field>
              <Field
                label="Text patterns"
                htmlFor={`s-rule-${i}-text`}
                hint="Regular expressions, one per line."
              >
                <textarea
                  id={`s-rule-${i}-text`}
                  className="input mono"
                  rows={3}
                  spellCheck={false}
                  placeholder={'\\d{4}-\\d{2}-\\d{2}T[\\d:.]+Z'}
                  value={rule.text_patterns}
                  onChange={(e) => setRule(i, 'text_patterns', e.target.value)}
                />
              </Field>
            </div>
          </div>
        ))}
        <div>
          <Button
            size="sm"
            onClick={() => set('rules', [...draft.rules, { snapshots: '', json_paths: '', text_patterns: '' }])}
          >
            Add rule
          </Button>
        </div>
      </fieldset>

      <div className="form-actions sticky-actions">
        <Button type="submit" variant="primary" disabled={!dirty || !canEdit} loading={update.isPending}>
          Save changes
        </Button>
        {dirty && (
          <Button variant="ghost" onClick={() => setDraft(original)}>
            Discard
          </Button>
        )}
        {saved && !dirty && <span className="muted">Saved</span>}
        {update.isError && <span className="field-error">{errorMessage(update.error)}</span>}
        {linkedElsewhere && (
          <Button
            variant="ghost"
            loading={update.isPending}
            onClick={() => update.mutate({ ...changes, repository_url: draft.repository_url ?? '', move_link: true }, saveCallbacks)}
          >
            Move it here
          </Button>
        )}
      </div>
    </form>
  )
}

/** Deleting the project (admins): typed confirmation in a dialog, then the organization's page. */
function DangerZone({ org, project, name }: { org: string; project: string; name: string }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [typed, setTyped] = useState('')
  const remove = useDeleteProject(org, project)
  const navigate = useNavigate()
  const qc = useQueryClient()
  const matches = typed.trim() === name.trim()

  const close = () => {
    dialog.current?.close()
    setTyped('')
    remove.reset()
  }

  return (
    <section className="danger-zone danger-zone-project" aria-labelledby="danger-zone-title">
      <h2 id="danger-zone-title">Danger zone</h2>
      <div className="danger-row">
        <div>
          <strong>Delete project</strong>{' '}
          <Help>Its builds, tokens and gallery go at once, and its data is purged after 7 days.</Help>
        </div>
        <Button variant="danger" onClick={() => dialog.current?.showModal()}>
          <TrashIcon size={14} /> Delete project
        </Button>
      </div>
      <dialog ref={dialog} className="confirm-dialog" aria-labelledby="delete-project-title" onClose={close}>
        <form
          method="dialog"
          onSubmit={(e) => {
            e.preventDefault()
            if (!matches) return
            remove.mutate(typed, {
              onSuccess: () => {
                dialog.current?.close()
                toast(`Deleted ${name}`)
                void navigate({ to: '/$org', params: { org } }).then(() => qc.removeQueries({ queryKey: keys.project(org, project) }))
              },
            })
          }}
        >
          <h2 id="delete-project-title">Delete {name}?</h2>
          <p className="confirm-note">
            Builds and snapshots are deleted for good after 7 days. If branch protection requires the VisualCI check,
            remove it there.
          </p>
          <Field label={`Type ${name} to confirm`} htmlFor="delete-project-confirm">
            <input
              id="delete-project-confirm"
              className="input"
              autoComplete="off"
              spellCheck={false}
              value={typed}
              onChange={(e) => setTyped(e.target.value)}
            />
          </Field>
          {remove.isError && <p className="field-error">{errorMessage(remove.error)}</p>}
          <div className="form-actions">
            <Button variant="ghost" onClick={close}>
              Cancel
            </Button>
            <Button type="submit" variant="destructive" disabled={!matches} loading={remove.isPending}>
              Delete project
            </Button>
          </div>
        </form>
      </dialog>
    </section>
  )
}

function Tokens({ org, project, data, canEdit }: { org: string; project: string; data: ProjectData; canEdit: boolean }) {
  const create = useCreateToken(org, project)
  const remove = useDeleteToken(org, project)
  const [name, setName] = useState('')
  const [created, setCreated] = useState<string | null>(null)
  const [confirming, setConfirming] = useState<number | null>(null)

  return (
    <div className="tokens">
      {!canEdit && <p className="hint">Only the organization’s admins can create and delete tokens.</p>}
      {canEdit && (
      <section className="panel">
        <h2>
          Create a token <Help>CI uses it to send builds. It can&rsquo;t approve anything.</Help>
        </h2>
        <form
          className="input-row"
          onSubmit={(e) => {
            e.preventDefault()
            create.mutate(name.trim() || 'CI', {
              onSuccess: ({ token }) => {
                setCreated(token)
                setName('')
              },
            })
          }}
        >
          <label htmlFor="token-name" className="sr-only">
            Token name
          </label>
          <input
            id="token-name"
            className="input"
            placeholder="CircleCI"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
          <Button type="submit" variant="primary" loading={create.isPending}>
            Create token
          </Button>
        </form>
        {create.isError && <p className="field-error">{errorMessage(create.error)}</p>}
        {created && (
          <div className="token-once" role="status">
            <div className="token-once-head">
              <strong>Copy this token now.</strong>
              <span className="muted">It won’t be shown again.</span>
            </div>
            <div className="token-value">
              <code className="mono">{created}</code>
              <CopyButton text={created} />
            </div>
          </div>
        )}
      </section>
      )}

      <section>
        <div className="section-head">
          <h2>Set up CI</h2>
        </div>
        <p className="muted">
          Add VisualCI after your tests. GitHub Actions needs no token; elsewhere, save one as{' '}
          <span className="mono">VISUALCI_TOKEN</span>.
        </p>
        <ProjectCiSnippet forge={data.project.forge} />
      </section>

      <section>
        <div className="section-head">
          <h2>Tokens</h2>
        </div>
        {data.tokens.length === 0 ? (
          <p className="muted">No tokens yet.</p>
        ) : (
          <div className="table-wrap">
            <table className="tbl">
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Token</th>
                  <th className="hide-sm">Last used</th>
                  <th className="hide-sm">Created</th>
                  <th className="num">
                    <span className="sr-only">Actions</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {data.tokens.map((t) => (
                  <tr key={t.id}>
                    <td>{t.name}</td>
                    <td className="mono muted">{t.prefix}…</td>
                    <td className="hide-sm muted">{timeAgo(t.last_used_at)}</td>
                    <td className="hide-sm muted">
                      <Ago at={t.created_at} />
                    </td>
                    <td className="num">
                      {!canEdit ? null : confirming === t.id ? (
                        <span className="confirm">
                          <Button
                            size="sm"
                            variant="danger"
                            loading={remove.isPending}
                            onClick={() => remove.mutate(t.id, { onSuccess: () => setConfirming(null) })}
                          >
                            Delete token
                          </Button>
                          <Button size="sm" variant="ghost" onClick={() => setConfirming(null)}>
                            Keep
                          </Button>
                        </span>
                      ) : (
                        <Button size="sm" variant="ghost" aria-label={`Delete ${t.name}`} onClick={() => setConfirming(t.id)}>
                          <TrashIcon size={14} /> Delete
                        </Button>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {remove.isError && <p className="field-error">{errorMessage(remove.error)}</p>}
      </section>
    </div>
  )
}
