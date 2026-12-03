import { useState, type ReactNode } from 'react'
import { Link, useNavigate } from '@tanstack/react-router'
import { CheckIcon } from '@phosphor-icons/react'
import { useCreateToken, useSetUpInstallation, useUpdateSetup } from '../api/hooks'
import type { InstallationSetUp, Org, SetupStepKey } from '../api/types'
import { apiUrl, mcpUrl } from '../lib/hosts'
import { Button, CodeBlock, CopyButton, Help } from './ui'
import { RequestBox } from './RequestBox'
import { AgentPrompt } from './AgentPrompt'
import githubActions from '../../content/docs/ci/github-actions.md?raw'
import circleci from '../../content/docs/ci/circleci.md?raw'
import gitlab from '../../content/docs/ci/gitlab.md?raw'
import buildkite from '../../content/docs/ci/buildkite.md?raw'

const TITLES: Record<SetupStepKey, string> = {
  install_github_app: 'Install the GitHub App',
  add_to_ci: 'Add VisualCI to CI',
  connect_agent: 'Connect your coding agent',
  review_changes: 'Review your first changes',
}

/** "Set up for acme: 3 projects." */
function projectCount(r: InstallationSetUp): string {
  const n = r.linked.length + r.already.length
  return n === 1 ? '1 project' : `${n} projects`
}

/** What setting an installation up did: its projects, and the repositories it couldn't add, with why. */
function SetUpResult({ result }: { result: InstallationSetUp }) {
  return (
    <div className="setup-result">
      <p>
        Set up for <strong>{result.account_login}</strong>: {projectCount(result)}.
        {result.note && <span className="muted"> {result.note}.</span>}
      </p>
      {result.skipped.length > 0 && (
        <details className="setup-skipped">
          <summary>
            {result.skipped.length === 1 ? '1 repository' : `${result.skipped.length} repositories`} not added
          </summary>
          <ul>
            {result.skipped.map((s) => (
              <li key={s.repository}>
                <span className="mono">{s.repository}</span> <span className="muted">{s.reason}</span>
              </li>
            ))}
          </ul>
        </details>
      )}
      {result.truncated && <p className="muted">Only the first 100 repositories were looked at. Add the rest by hand.</p>}
    </div>
  )
}

function InstallGithubApp({ org, data, onCreateProject }: { org: string; data: Org; onCreateProject?: () => void }) {
  const setup = data.setup
  const navigate = useNavigate()
  const setUp = useSetUpInstallation()
  const [pending, setPending] = useState<string | null>(null)
  const offers = setup.installations.filter((i) => i.organization === null)
  const elsewhere = setup.installations.filter((i) => i.organization !== null && i.organization !== org)
  const results = setup.github.flatMap((g) => (g.result ? [g.result] : []))
  const go = (id: string) => {
    setPending(id)
    setUp.mutate(id, {
      onSuccess: (r) => {
        if (r.organization !== org) navigate({ to: '/$org', params: { org: r.organization }, search: { setup: 'add_to_ci', installation: r.installation_id } })
      },
      onSettled: () => setPending(null),
    })
  }
  return (
    <>
      {results.map((r) => (
        <SetUpResult key={r.installation_id} result={r} />
      ))}
      {offers.length > 0 && (
        <ul className="setup-offers">
          {offers.map((o) => (
            <li key={o.installation_id} className="setup-offer">
              <span>
                Already installed on <strong>{o.account_login}</strong>
              </span>
              <Button size="sm" variant="primary" loading={pending === o.installation_id} disabled={pending !== null} onClick={() => go(o.installation_id)}>
                Set it up
              </Button>
            </li>
          ))}
        </ul>
      )}
      {setUp.error && (
        <p className="field-error" role="alert">
          {setUp.error.message}
        </p>
      )}
      {elsewhere.map((o) => (
        <p key={o.installation_id} className="muted">
          The GitHub App on <strong>{o.account_login}</strong> is set up in the{' '}
          <Link to="/$org" params={{ org: o.organization! }}>
            {o.organization}
          </Link>{' '}
          organization.
        </p>
      ))}
      <div className="setup-row">
        <a
          className={offers.length || results.length ? 'btn btn-sm' : 'btn btn-sm btn-primary'}
          href={setup.install_url}
        >
          {offers.length || results.length ? 'Install on another account' : 'Install on GitHub'}
        </a>
        <Help>
          Pick the repositories to test. Each one you maintain becomes a project here, with checks on its pull requests
          and access that follows people’s permission on it. It can’t read your code.
        </Help>
      </div>
      {onCreateProject && (
        <p className="muted">
          Not on GitHub?{' '}
          <button type="button" className="link-btn" onClick={onCreateProject}>
            Create a project by hand
          </button>
          .
        </p>
      )}
    </>
  )
}

/** The first code block of a docs page: the CI snippets live in the docs, once. */
function firstBlock(markdown: string): string {
  return markdown.match(/```\w*\n([\s\S]*?)```/)?.[1].trimEnd() ?? ''
}

function Tabs<T extends string>({ label, tabs, value, onChange }: { label: string; tabs: readonly T[]; value: T; onChange: (t: T) => void }) {
  return (
    <div className="seg seg-sm setup-tabs" role="radiogroup" aria-label={label}>
      {tabs.map((t) => (
        <button key={t} type="button" role="radio" aria-checked={value === t} className="seg-btn" onClick={() => onChange(t)}>
          {t}
        </button>
      ))}
    </div>
  )
}

const AGENTS = ['Claude Code', 'Codex', 'Cursor', 'VS Code', 'ChatGPT', 'Other'] as const
type Agent = (typeof AGENTS)[number]

function ConnectAgent() {
  const [agent, setAgent] = useState<Agent>('Claude Code')
  const url = mcpUrl()
  const production = url === 'https://mcp.visualci.com/mcp'
  const how: Record<Agent, { code: string; label: string; note?: string }> = {
    'Claude Code': production
      ? {
          code: '$ claude plugin marketplace add DocSpring/visualci\n$ claude plugin install visualci@visualci',
          label: 'shell',
          note: 'Then run /mcp and sign in.',
        }
      : { code: `$ claude mcp add --transport http visualci ${url}`, label: 'shell', note: 'Then run /mcp and sign in.' },
    Codex: { code: `$ codex mcp add visualci --url ${url}\n$ codex mcp login visualci`, label: 'shell' },
    Cursor: {
      code: JSON.stringify({ mcpServers: { visualci: { url } } }, null, 2),
      label: '.cursor/mcp.json',
    },
    'VS Code': {
      code: `$ code --add-mcp '${JSON.stringify({ name: 'visualci', type: 'http', url })}'`,
      label: 'shell',
    },
    ChatGPT: { code: url, label: 'connector URL', note: 'Add it as a custom connector. The same works in claude.ai.' },
    Other: { code: url, label: 'MCP server URL', note: 'Streamable HTTP, with OAuth sign-in.' },
  }
  const h = how[agent]
  return (
    <>
      <Tabs label="Coding agent" tabs={AGENTS} value={agent} onChange={setAgent} />
      <CodeBlock code={h.code} label={h.label} />
      {h.note && <p className="muted">{h.note}</p>}
      <AgentPrompt label="Then ask it:" />
    </>
  )
}

const PROVIDERS = ['GitHub Actions', 'CircleCI', 'GitLab', 'Buildkite', 'Other'] as const
type Provider = (typeof PROVIDERS)[number]

const SNIPPETS: Record<Provider, { code: string; label: string; secret: string; docs: string }> = {
  'GitHub Actions': { code: firstBlock(githubActions), label: '.github/workflows/ci.yml', secret: 'a repository secret', docs: 'github-actions' },
  CircleCI: { code: firstBlock(circleci), label: '.circleci/config.yml', secret: 'a project environment variable', docs: 'circleci' },
  GitLab: { code: firstBlock(gitlab), label: '.gitlab-ci.yml', secret: 'a masked CI/CD variable', docs: 'gitlab' },
  Buildkite: { code: firstBlock(buildkite), label: 'pipeline.yml', secret: 'a pipeline secret', docs: 'buildkite' },
  Other: {
    code: [
      '$ export VISUALCI_BUILD_ID=$(visualci build create)',
      '$ # run your tests, then:',
      '$ visualci upload spec/artifacts',
      '$ visualci build finalize',
    ].join('\n'),
    label: 'shell',
    secret: 'a secret',
    docs: 'other',
  },
}

function AddToCi({ org, projects }: { org: string; projects: Org['projects'] }) {
  const [project, setProject] = useState(projects[0]?.slug ?? '')
  const [provider, setProvider] = useState<Provider>('GitHub Actions')
  const [token, setToken] = useState<string | null>(null)
  const create = useCreateToken(org, project)
  const s = SNIPPETS[provider]
  const api = apiUrl()
  if (!project) return <p className="muted">Install the GitHub App first: it makes a project for each repository.</p>
  return (
    <>
      <div className="setup-row">
        {projects.length > 1 && (
          <select className="input setup-project" aria-label="Project" value={project} onChange={(e) => { setProject(e.target.value); setToken(null) }}>
            {projects.map((p) => (
              <option key={p.slug} value={p.slug}>
                {p.name}
              </option>
            ))}
          </select>
        )}
        {!token && (
          <Button size="sm" variant="primary" loading={create.isPending} onClick={() => create.mutate('CI', { onSuccess: ({ token }) => setToken(token) })}>
            Create a token
          </Button>
        )}
      </div>
      {token && (
        <div className="token-once" role="status">
          <div className="token-once-head">
            <strong>Save it as VISUALCI_TOKEN, {s.secret}.</strong>
            <span className="muted">It won’t be shown again.</span>
          </div>
          <div className="token-value">
            <code className="mono">{token}</code>
            <CopyButton text={token} />
          </div>
        </div>
      )}
      <Tabs label="CI provider" tabs={PROVIDERS} value={provider} onChange={setProvider} />
      <CodeBlock code={s.code} label={s.label} />
      <p className="muted">
        {api !== 'https://api.visualci.com' && (
          <>
            Set <span className="mono">VISUALCI_API_URL={api}</span> too.{' '}
          </>
        )}
        <a href={`/docs/ci/${s.docs}/`}>{provider} guide</a>
      </p>
    </>
  )
}

function ReviewChanges({ org, projects }: { org: string; projects: Org['projects'] }) {
  const built = projects.find((p) => p.last_build)
  return (
    <p className="muted">
      Your agent reviews each build with <span className="mono">get_build</span> and approves with{' '}
      <span className="mono">review</span>.{' '}
      {built?.last_build && (
        <Link to="/$org/$project/builds/$number" params={{ org, project: built.slug, number: built.last_build.number }}>
          Open build #{built.last_build.number}
        </Link>
      )}
    </p>
  )
}

export function SetupChecklist({
  org,
  data,
  onCreateProject,
  focus,
  installation,
}: {
  org: string
  data: Org
  onCreateProject?: () => void
  /** The step to open (the Setup URL lands on `add_to_ci`); else the next one. */
  focus?: SetupStepKey
  /** The installation just set up, to say what it did. */
  installation?: string
}) {
  const update = useUpdateSetup(org)
  const setup = data.setup
  const [open, setOpen] = useState<SetupStepKey | null>(focus ?? setup.next)
  const just = installation ? setup.github.find((g) => g.installation_id === installation)?.result : undefined
  const body: Record<SetupStepKey, ReactNode> = {
    connect_agent: <ConnectAgent />,
    install_github_app: <InstallGithubApp org={org} data={data} onCreateProject={onCreateProject} />,
    add_to_ci: <AddToCi org={org} projects={data.projects} />,
    review_changes: <ReviewChanges org={org} projects={data.projects} />,
  }
  const doneCount = setup.steps.filter((s) => s.done).length

  return (
    <section className="setup" aria-labelledby="setup-title">
      <div className="section-head">
        <h2 id="setup-title">
          Set up VisualCI <span className="muted setup-count">{doneCount} of {setup.steps.length}</span>
        </h2>
        <Button size="sm" variant="ghost" loading={update.isPending} onClick={() => update.mutate(true)}>
          Hide
        </Button>
      </div>
      {just && (
        <p className="setup-landed" role="status">
          VisualCI is set up for <strong>{just.account_login}</strong>: {projectCount(just)}. Next, add it to CI.
        </p>
      )}
      <ol className="setup-steps">
        {setup.steps.map((s, i) => {
          const expanded = open === s.key
          return (
            <li key={s.key} className="setup-step" data-done={s.done || undefined} data-open={expanded || undefined}>
              <button
                type="button"
                className="setup-step-head"
                aria-expanded={expanded}
                onClick={() => setOpen(expanded ? null : s.key)}
              >
                <span className="setup-mark" aria-hidden>
                  {s.done ? <CheckIcon size={12} weight="bold" /> : i + 1}
                </span>
                <span className="setup-step-title">{TITLES[s.key]}</span>
                {s.done && <span className="sr-only">(done)</span>}
              </button>
              {expanded && <div className="setup-step-body">{body[s.key]}</div>}
            </li>
          )
        })}
      </ol>
      <RequestBox />
    </section>
  )
}
