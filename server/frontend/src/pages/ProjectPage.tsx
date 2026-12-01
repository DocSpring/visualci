import { useEffect, useState } from 'react'
import { Link, getRouteApi, useNavigate } from '@tanstack/react-router'
import { GitBranchIcon, GitPullRequestIcon, TrashIcon } from '@phosphor-icons/react'
import { useCreateToken, useDeleteToken, useProject, useUpdateProject } from '../api/hooks'
import type { BuildSummary, CiMode, ProjectData, ProjectSettings, PublicGallery, ScopedIgnoreRule } from '../api/types'
import { errorMessage } from '../api/client'
import { QueryState } from '../components/QueryState'
import { BuildResult, Button, CodeBlock, CopyButton, Empty, Field, Help, Pill, StatCounts } from '../components/ui'
import { fullDate, shortSha, timeAgo } from '../lib/format'
import { apiUrl } from '../lib/hosts'

export type ProjectTab = 'settings' | 'tokens'

const route = getRouteApi('/_app/$org/$project')

export function ProjectPage() {
  const { org, project } = route.useParams()
  const { tab } = route.useSearch()
  const q = useProject(org, project)

  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  // A visitor to a public project (the demo) sees its builds only.
  const member = q.data.member !== false
  const { project: p } = q.data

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
                {p.renderer} at {p.dpi} dpi
              </span>
            )}
            <span>{p.threshold === 0 ? 'exact match' : `threshold ${p.threshold}`}</span>
            <span>{p.ci_mode} mode</span>
            {p.repository_url && (
              <a href={p.repository_url} target="_blank" rel="noreferrer" className="mono">
                {p.repository_url.replace(/^https:\/\//, '')}
              </a>
            )}
          </p>
        </div>
      </div>

      <nav className="tabs" aria-label="Project sections">
        <Link to="/$org/$project" params={{ org, project }} search={{}} data-active={!tab || undefined}>
          Builds <span className="tab-count">{q.data.builds.length}</span>
        </Link>
        {member && (
          <>
            <Link to="/$org/$project" params={{ org, project }} search={{ tab: 'settings' }} data-active={tab === 'settings' || undefined}>
              Settings
            </Link>
            <Link to="/$org/$project" params={{ org, project }} search={{ tab: 'tokens' }} data-active={tab === 'tokens' || undefined}>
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
        />
      )}
      {member && tab === 'tokens' && <Tokens org={org} project={project} data={q.data} canEdit={q.data.role === 'admin'} />}
    </div>
  )
}

/** What the project makes public: the manifest and each screenshot's URL. */
function PublicList({ gallery }: { gallery: PublicGallery }) {
  if (!gallery.enabled) return <p className="hint">The gallery is off: nothing is public.</p>
  if (!gallery.manifest_url)
    return (
      <p className="hint">
        Nothing is public. Add <span className="mono">gallery</span> groups to visualci.yml to publish screenshots.{' '}
        <a href="/docs/gallery/">How</a>
      </p>
    )
  return (
    <div className="public-list">
      <p className="hint">
        {gallery.items.length} {gallery.items.length === 1 ? 'screenshot is' : 'screenshots are'} public. Manifest:{' '}
        <a className="mono" href={gallery.manifest_url} target="_blank" rel="noreferrer">
          {gallery.manifest_url.replace(/^https?:\/\//, '')}
        </a>
      </p>
      <div className="table-wrap">
        <table className="tbl">
          <thead>
            <tr>
              <th>Group</th>
              <th>Screenshot</th>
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
          </tbody>
        </table>
      </div>
    </div>
  )
}

function setupSnippet(token?: string) {
  const api = apiUrl()
  const lines = [`$ export VISUALCI_TOKEN=${token ?? 'vci_…'}`]
  // The CLI's default is https://api.visualci.com; a dev server or self-hosted install has to say where it is.
  if (api !== 'https://api.visualci.com') lines.push(`$ export VISUALCI_API_URL=${api}`)
  lines.push(
    '$ export VISUALCI_BUILD_ID=$(visualci build create)',
    '$ visualci upload spec/artifacts/pdfs',
    '$ visualci build finalize --wait',
  )
  return lines.join('\n')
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
    return (
      <Empty title="No builds yet">
        <p className="muted">
          Create a token, then run this in CI:
        </p>
        <CodeBlock code={setupSnippet()} />
      </Empty>
    )
  }
  return (
    <div className="table-wrap">
      <table className="tbl builds-tbl">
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
              <td>
                <BuildRef org={org} project={project} b={b} />
              </td>
              <td>
                <span className="branch">
                  <GitBranchIcon size={14} aria-hidden />
                  <span className="mono">{b.branch || 'unknown'}</span>
                  {b.pr_number != null && (
                    <span className="muted mono pr">
                      <GitPullRequestIcon size={13} aria-hidden />
                      {b.pr_number}
                    </span>
                  )}
                  <span className="mono muted sha">{shortSha(b.commit_sha)}</span>
                  {b.mode === 'local' && (
                    <Pill tone="accent" title="Run from a laptop. Approving its changes sets the baselines for its branch.">
                      local
                    </Pill>
                  )}
                </span>
              </td>
              <td>
                <BuildResult build={b} />
              </td>
              <td className="hide-sm">
                <StatCounts stats={b.stats} limit={3} />
              </td>
              <td className="num muted nowrap" title={fullDate(b.created_at)}>
                {timeAgo(b.created_at)}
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

/** An ignore rule as edited: its paths and patterns as text, one per line. */
type RuleDraft = { snapshots: string; json_paths: string; text_patterns: string }

type Draft = Omit<ProjectSettings, 'forge' | 'forge_app_installed' | 'ignore_rules'> & { rules: RuleDraft[] }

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
  ignore_anti_aliasing: s.ignore_anti_aliasing,
  gallery_enabled: s.gallery_enabled,
  rules: s.ignore_rules.map((r) => ({
    snapshots: r.snapshots,
    json_paths: r.json_paths.join('\n'),
    text_patterns: r.text_patterns.join('\n'),
  })),
})

const toRules = (rules: RuleDraft[]): ScopedIgnoreRule[] =>
  rules
    .map((r) => ({ snapshots: r.snapshots.trim(), json_paths: lines(r.json_paths), text_patterns: lines(r.text_patterns) }))
    .filter((r) => r.snapshots || r.json_paths.length || r.text_patterns.length)

function Settings({
  org,
  project,
  settings,
  seenInCi,
  canEdit,
  gallery,
}: {
  org: string
  project: string
  settings: ProjectSettings
  seenInCi: string | null
  canEdit: boolean
  gallery: PublicGallery
}) {
  const update = useUpdateProject(org, project)
  const navigate = useNavigate()
  const [draft, setDraft] = useState<Draft>(() => toDraft(settings))
  const [saved, setSaved] = useState(false)
  useEffect(() => setDraft(toDraft(settings)), [settings])

  const original = toDraft(settings)
  const { rules: _rules, ...fields } = Object.fromEntries(
    (Object.keys(draft) as (keyof Draft)[]).filter((k) => draft[k] !== original[k]).map((k) => [k, draft[k]]),
  ) as Partial<Draft>
  const rulesChanged = JSON.stringify(toRules(draft.rules)) !== JSON.stringify(toRules(original.rules))
  // An empty repository URL unlinks the project (the server reads null as "unchanged").
  if ('repository_url' in fields && !fields.repository_url) fields.repository_url = ''
  const changes: Partial<ProjectSettings> = rulesChanged
    ? { ...fields, ignore_rules: toRules(draft.rules) }
    : fields
  const dirty = Object.keys(fields).length > 0 || rulesChanged
  const set = <K extends keyof Draft>(k: K, v: Draft[K]) => {
    setSaved(false)
    setDraft((d) => ({ ...d, [k]: v }))
  }
  const setRule = (i: number, k: keyof RuleDraft, v: string) =>
    set(
      'rules',
      draft.rules.map((r, j) => (j === i ? { ...r, [k]: v } : r)),
    )

  return (
    <form
      className="settings"
      onSubmit={(e) => {
        e.preventDefault()
        update.mutate(changes, {
          onSuccess: (s) => {
            setSaved(true)
            if (s.slug !== project) {
              navigate({ to: '/$org/$project', params: { org, project: s.slug }, search: { tab: 'settings' }, replace: true })
            }
          },
        })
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
            settings.forge_app_installed
              ? 'The VisualCI GitHub App is installed: pull requests get a check, and people’s access to this organization follows their permission on the repository.'
              : 'Linking needs the VisualCI GitHub App installed on the repository, and you to be its admin or maintainer on GitHub.'
          }
        >
          <input
            id="s-repo"
            className="input mono"
            placeholder="https://github.com/owner/repo"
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
      </fieldset>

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
      </fieldset>

      <fieldset className="settings-group" disabled={!canEdit}>
        <legend>Rendering and diffs</legend>
        <div className="field-pair">
          <Field label="PDF renderer" htmlFor="s-renderer">
            <select
              id="s-renderer"
              className="input"
              value={draft.renderer}
              onChange={(e) => set('renderer', e.target.value as Draft['renderer'])}
            >
              <option value="pdfbox">PDFBox</option>
              <option value="mutool">mutool</option>
            </select>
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
        <Field
          label="Threshold"
          htmlFor="s-threshold"
          hint="0 compares exactly; above 0 is a colour threshold, for screenshots."
        >
          <input
            id="s-threshold"
            className="input mono input-short"
            type="number"
            min={0}
            max={1}
            step="any"
            required
            value={draft.threshold}
            onChange={(e) => set('threshold', Number(e.target.value))}
          />
        </Field>
        <label className="check">
          <input
            type="checkbox"
            checked={draft.ignore_anti_aliasing}
            onChange={(e) => set('ignore_anti_aliasing', e.target.checked)}
          />
          <span>
            <strong>
              Ignore anti-aliased pixels <Help>Only with a threshold above 0.</Help>
            </strong>
          </span>
        </label>
      </fieldset>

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
      </div>
    </form>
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
          Save it as <span className="mono">VISUALCI_TOKEN</span>, then run:
        </p>
        <CodeBlock code={setupSnippet(created ?? undefined)} />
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
                    <td className="hide-sm muted" title={fullDate(t.created_at)}>
                      {timeAgo(t.created_at)}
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
