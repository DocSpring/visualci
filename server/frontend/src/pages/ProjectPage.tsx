import { useEffect, useState } from 'react'
import { Link, getRouteApi, useNavigate } from '@tanstack/react-router'
import { GitBranchIcon, GitPullRequestIcon, TrashIcon } from '@phosphor-icons/react'
import { useCreateToken, useDeleteToken, useProject, useUpdateProject } from '../api/hooks'
import type { BuildSummary, CiMode, ProjectData, ProjectSettings, ScopedIgnoreRule } from '../api/types'
import { errorMessage } from '../api/client'
import { QueryState } from '../components/QueryState'
import { BuildResult, Button, CodeBlock, CopyButton, Empty, Field, Pill, StatCounts } from '../components/ui'
import { fullDate, shortSha, timeAgo } from '../lib/format'
import { apiUrl } from '../lib/hosts'

export type ProjectTab = 'settings' | 'tokens'

const route = getRouteApi('/_app/$org/$project')

export function ProjectPage() {
  const { org, project } = route.useParams()
  const { tab } = route.useSearch()
  const q = useProject(org, project)

  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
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
            <span>
              {p.renderer} at {p.dpi} dpi
            </span>
            <span>{p.threshold === 0 ? 'exact match' : `threshold ${p.threshold}`}</span>
            <span>{p.ci_mode} mode</span>
            {p.github_repo && (
              <a href={`https://github.com/${p.github_repo}`} target="_blank" rel="noreferrer" className="mono">
                {p.github_repo}
              </a>
            )}
          </p>
        </div>
      </div>

      <nav className="tabs" aria-label="Project sections">
        <Link to="/$org/$project" params={{ org, project }} search={{}} data-active={!tab || undefined}>
          Builds <span className="tab-count">{q.data.builds.length}</span>
        </Link>
        <Link to="/$org/$project" params={{ org, project }} search={{ tab: 'settings' }} data-active={tab === 'settings' || undefined}>
          Settings
        </Link>
        <Link to="/$org/$project" params={{ org, project }} search={{ tab: 'tokens' }} data-active={tab === 'tokens' || undefined}>
          Tokens <span className="tab-count">{q.data.tokens.length}</span>
        </Link>
      </nav>

      {!tab && <Builds org={org} project={project} data={q.data} />}
      {tab === 'settings' && <Settings org={org} project={project} settings={p} />}
      {tab === 'tokens' && <Tokens org={org} project={project} data={q.data} />}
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
          Create a token on the Tokens tab, then run this in CI after your tests have written their PDFs.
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
  { value: 'review', title: 'Review', body: 'CI passes. The GitHub check stays pending until someone approves.' },
  { value: 'strict', title: 'Strict', body: 'CI fails on any change that isn’t approved yet.' },
  { value: 'wait', title: 'Wait', body: 'CI waits until someone approves or rejects, then passes or fails.' },
]

/** An ignore rule as edited: its paths and patterns as text, one per line. */
type RuleDraft = { snapshots: string; json_paths: string; text_patterns: string }

type Draft = Omit<ProjectSettings, 'github_installation_id' | 'ignore_rules'> & { rules: RuleDraft[] }

const lines = (text: string) =>
  text
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)

const toDraft = (s: ProjectSettings): Draft => ({
  slug: s.slug,
  name: s.name,
  github_repo: s.github_repo,
  default_branch: s.default_branch,
  ci_mode: s.ci_mode,
  renderer: s.renderer,
  dpi: s.dpi,
  threshold: s.threshold,
  ignore_anti_aliasing: s.ignore_anti_aliasing,
  ai_summaries: s.ai_summaries,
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

function Settings({ org, project, settings }: { org: string; project: string; settings: ProjectSettings }) {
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
      <fieldset className="settings-group">
        <legend>Project</legend>
        <Field label="Name" htmlFor="s-name">
          <input id="s-name" className="input" required value={draft.name} onChange={(e) => set('name', e.target.value)} />
        </Field>
        <Field
          label="Slug"
          htmlFor="s-slug"
          hint={`Part of its address and of ${org}/${draft.slug || 'slug'} in the CLI and MCP. Renaming keeps its builds, baselines and tokens; the old address stops working.`}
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
        <Field label="Default branch" htmlFor="s-branch" hint="Builds on this branch become the baseline once approved.">
          <input
            id="s-branch"
            className="input mono"
            required
            value={draft.default_branch}
            onChange={(e) => set('default_branch', e.target.value)}
          />
        </Field>
        <Field
          label="GitHub repository"
          htmlFor="s-repo"
          hint={
            settings.github_installation_id
              ? 'The GitHub App is installed: builds report a check on each commit.'
              : 'Install the VisualCI GitHub App on this repository to get checks on pull requests.'
          }
        >
          <input
            id="s-repo"
            className="input mono"
            placeholder="owner/repo"
            value={draft.github_repo ?? ''}
            onChange={(e) => set('github_repo', e.target.value.trim() || null)}
          />
        </Field>
      </fieldset>

      <fieldset className="settings-group">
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
              <strong>{m.title}</strong>
              <span className="muted">{m.body}</span>
            </label>
          ))}
        </div>
      </fieldset>

      <fieldset className="settings-group">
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
          <Field label="DPI" htmlFor="s-dpi" hint="36 to 600. Changing it re-renders every page.">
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
          hint="0 is exact: one changed pixel is a change. Above 0 is a perceptual colour threshold (0 to 1), mostly for browser screenshots."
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
            <strong>Ignore anti-aliased pixels</strong>
            <span className="muted">Only applies with a threshold above 0.</span>
          </span>
        </label>
      </fieldset>

      <fieldset className="settings-group">
        <legend>Text snapshots</legend>
        <p className="muted settings-note">
          Values that change on every run (timestamps, generated IDs) are replaced with <code>[ignored]</code> before
          text, JSON and HTML snapshots are compared. Each rule applies to the snapshots its glob matches. A build whose{' '}
          <code>visualci.yml</code> has <code>ignore</code> uses the file&rsquo;s rules instead.
        </p>
        {draft.rules.map((rule, i) => (
          <div className="ignore-rule" key={i}>
            <div className="ignore-rule-head">
              <Field
                label="Snapshots"
                htmlFor={`s-rule-${i}-snapshots`}
                hint="A glob over snapshot names: api/invoices/**, emails/*.html, or ** for every snapshot."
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
                hint="One per line: $.generated_at, $.items[*].id, $..request_id."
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
                hint="Regular expressions, one per line, e.g. \d{4}-\d{2}-\d{2}."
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
        <Button type="submit" variant="primary" disabled={!dirty} loading={update.isPending}>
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

function Tokens({ org, project, data }: { org: string; project: string; data: ProjectData }) {
  const create = useCreateToken(org, project)
  const remove = useDeleteToken(org, project)
  const [name, setName] = useState('')
  const [created, setCreated] = useState<string | null>(null)
  const [confirming, setConfirming] = useState<number | null>(null)

  return (
    <div className="tokens">
      <section className="panel">
        <h2>Create a token</h2>
        <p className="muted">CI uses a project token to create builds and upload snapshots. It can’t approve anything.</p>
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

      <section>
        <div className="section-head">
          <h2>Set up CI</h2>
        </div>
        <p className="muted">
          Store the token as a secret named <span className="mono">VISUALCI_TOKEN</span>, then run:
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
                      {confirming === t.id ? (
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
