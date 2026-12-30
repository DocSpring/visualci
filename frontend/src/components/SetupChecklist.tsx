import { useState, type ReactNode } from 'react'
import { Link, useNavigate } from '@tanstack/react-router'
import { CheckIcon } from '@phosphor-icons/react'
import { useCreateToken, useProject, useSetUpInstallation, useUpdateSetup } from '../api/hooks'
import type { InstallationSetUp, Org, SetupStepKey } from '../api/types'
import { apiUrl, mcpUrl, siteUrl } from '../lib/hosts'
import { claudeConnect, setupPrompt } from '../lib/agentPrompts'
import { Button, CodeBlock, CopyButton, Help } from './ui'
import { RequestLink } from './RequestBox'
import { Select } from './Select'
import { GithubSyncNotice } from './GithubSyncNotice'
import { demoUrl } from '../lib/demo'
import { trackPromptCopied } from '../lib/track'
import githubActions from '../../content/docs/ci/github-actions.md?raw'
import circleci from '../../content/docs/ci/circleci.md?raw'
import gitlab from '../../content/docs/ci/gitlab.md?raw'
import buildkite from '../../content/docs/ci/buildkite.md?raw'
import codeberg from '../../content/docs/ci/codeberg.md?raw'

const TITLES: Record<SetupStepKey, string> = {
  install_github_app: 'Install the GitHub App',
  add_gitlab_project: 'Add a GitLab project',
  add_forgejo_project: 'Add a Codeberg repository',
  connect_agent: 'Connect your coding agent',
  add_to_ci: 'Add VisualCI to CI',
  review_changes: 'Review your first changes',
}

/** An installation set up for this organization: its repositories are picked in the repository picker. */
function SetUpResult({ org, result }: { org: string; result: InstallationSetUp }) {
  return (
    <div className="setup-result">
      <p>
        Set up for <strong>{result.account_login}</strong>.{result.note && <span className="muted"> {result.note}.</span>}{' '}
        <Link to="/$org/repositories" params={{ org }} search={{ installation: result.installation_id }}>
          Pick its repositories
        </Link>
      </p>
    </div>
  )
}

/** `creating`: the by-hand form is open below, and its Create project is the page's one primary button. */
function InstallGithubApp(props: { org: string; data: Org; onCreateProject?: () => void; creating?: boolean }) {
  const { org, data, onCreateProject, creating } = props
  const setup = data.setup
  const navigate = useNavigate()
  const setUp = useSetUpInstallation()
  const [pending, setPending] = useState<string | null>(null)
  const offers = setup.installations.filter((i) => i.organization === null)
  const elsewhere = setup.installations.filter((i) => i.organization !== null && i.organization !== org)
  const results = setup.github.flatMap((g) => (g.result ? [g.result] : []))
  // Installing stops being the primary action once something else is: an installation to set up, one just set up, the
  // by-hand form open, or a project made by hand
  const primary = !offers.length && !results.length && !creating && data.projects.length === 0
  const go = (id: string) => {
    setPending(id)
    setUp.mutate(id, {
      // Set up: on to its repository picker (in whichever organization it's set up for)
      onSuccess: (r) => navigate({ to: '/$org/repositories', params: { org: r.organization }, search: { installation: r.installation_id } }),
      onSettled: () => setPending(null),
    })
  }
  return (
    <>
      {results.map((r) => (
        <SetUpResult key={r.installation_id} org={org} result={r} />
      ))}
      {(setup.github_sync !== 'syncing' || offers.length === 0) && (
        <GithubSyncNotice sync={setup.github_sync} signIn={`/auth/github?return_to=${encodeURIComponent(`/${org}`)}`} what="installations" />
      )}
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
      <div className="setup-row">
        <a
          className={primary ? 'btn btn-sm btn-primary' : 'btn btn-sm'}
          href={offers.length || results.length ? '/github/install/another' : setup.install_url}
        >
          {offers.length || results.length ? 'Install on another account' : 'Install on GitHub'}
        </a>
        <Help>
          It posts a check on each pull request, and one comment when something changes. It doesn't copy your code.
          Uninstall it on GitHub any time.
        </Help>
      </div>
      {!offers.length && !results.length && setup.github.length === 0 && (
        <p className="muted">
          Not ready to install? <a className="link-btn" href={demoUrl()}>See a demo build</a>, or{' '}
          <a className="link-btn" href="/cli/local">run VisualCI locally</a>.
        </p>
      )}
      {setup.github.length > 0 && (
        <p className="muted">
          <Link to="/$org/settings" params={{ org }} hash="github">
            Manage installations
          </Link>
        </p>
      )}
      {elsewhere.length > 0 && (
        // Installations set up in other organizations: for reference, below this step's action
        <div className="setup-elsewhere">
          <h4>Your other GitHub installations</h4>
          <ul>
            {elsewhere.map((o) => (
              <li key={o.installation_id}>
                {o.account_login}: in{' '}
                <Link to="/$org" params={{ org: o.organization! }}>
                  {o.organization}
                </Link>
              </li>
            ))}
          </ul>
        </div>
      )}
      {onCreateProject && (
        <p className="muted">
          Rather not install the App?{' '}
          <button type="button" className="link-btn" onClick={onCreateProject}>
            Create a project by hand
          </button>
          .
        </p>
      )}
    </>
  )
}

/** The first step for someone signed in only with GitLab, or only with Codeberg: the Add repositories page. */
function AddForgeProject({ org, codeberg }: { org: string; codeberg?: boolean }) {
  const [thing, checks] = codeberg ? ['repository', 'pull request'] : ['project', 'merge request']
  return (
    <div className="setup-row">
      <Link to="/$org/repositories" params={{ org }} search={codeberg ? { source: 'forgejo' } : {}} className="btn btn-sm btn-primary">
        {codeberg ? 'Add a Codeberg repository' : 'Add a GitLab project'}
      </Link>
      <Help>{`Paste a ${thing}'s address. It becomes a VisualCI project with ${checks} checks.`}</Help>
    </div>
  )
}

/** The first code block of a docs page: the CI snippets live in the docs, once. */
// The docs' snippets say {{cli_version}} and {{cli_sha256}}, filled in at build time with the newest CLI release and its
// Linux download's checksum (x.y.z and <sha256> in tests).
const CLI_VERSION = typeof __VISUALCI_CLI_VERSION__ === 'undefined' ? 'x.y.z' : __VISUALCI_CLI_VERSION__
const CLI_SHA256 = typeof __VISUALCI_CLI_SHA256__ === 'undefined' ? '<sha256>' : __VISUALCI_CLI_SHA256__

/** The page's `n`th code block (from 0), with the CLI's version and checksum filled in. */
function nthBlock(markdown: string, n: number): string {
  const block = [...markdown.matchAll(/```\w*\n([\s\S]*?)```/g)][n]?.[1].trimEnd() ?? ''
  return block.replace(/\{\{cli_version\}\}/g, CLI_VERSION).replace(/\{\{cli_sha256\}\}/g, CLI_SHA256)
}

const firstBlock = (markdown: string) => nthBlock(markdown, 0)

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

function ConnectAgent({ onSkip }: { onSkip: () => void }) {
  const [agent, setAgent] = useState<Agent>('Claude Code')
  const url = mcpUrl()
  const how: Record<Agent, { code: string; label: string; note?: string }> = {
    'Claude Code': { code: claudeConnect(url).map((c) => `$ ${c}`).join('\n'), label: 'shell', note: 'Then run /mcp and sign in.' },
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
      <p className="muted">
        Only adding VisualCI to CI?{' '}
        <button type="button" className="link-btn" onClick={onSkip}>
          Skip to step 3
        </button>
      </p>
    </>
  )
}

const PROVIDERS = ['GitHub Actions', 'CircleCI', 'GitLab', 'Forgejo', 'Woodpecker', 'Buildkite', 'Other'] as const
type Provider = (typeof PROVIDERS)[number]

const SNIPPETS: Record<Provider, { code: string; label: string; secret: string; docs: string }> = {
  'GitHub Actions': { code: firstBlock(githubActions), label: '.github/workflows/ci.yml', secret: 'a repository secret', docs: 'github-actions' },
  CircleCI: { code: firstBlock(circleci), label: '.circleci/config.yml', secret: 'a project environment variable', docs: 'circleci' },
  GitLab: { code: firstBlock(gitlab), label: '.gitlab-ci.yml', secret: 'a masked CI/CD variable', docs: 'gitlab' },
  Forgejo: { code: nthBlock(codeberg, 0), label: '.forgejo/workflows/visual.yml', secret: 'a repository secret', docs: 'codeberg/#forgejo-actions' },
  Woodpecker: { code: nthBlock(codeberg, 1), label: '.woodpecker/visual.yml', secret: 'a repository secret', docs: 'codeberg/#woodpecker' },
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

/** The snippet for a project's forge: GitLab's for a GitLab project, Woodpecker's (Codeberg's CI) for a Forgejo one,
 * else GitHub Actions'. */
function forgeProvider(forge: string | null | undefined): Provider {
  return forge === 'gitlab' ? 'GitLab' : forge === 'forgejo' ? 'Woodpecker' : 'GitHub Actions'
}

/** The CI provider's snippet, from its docs page, with tabs for the others and a link to its guide. */
function CiSnippet({ provider, setProvider }: { provider: Provider; setProvider: (p: Provider) => void }) {
  const s = SNIPPETS[provider]
  const api = apiUrl()
  return (
    <div className="ci-snippet">
      <Tabs label="CI provider" tabs={PROVIDERS} value={provider} onChange={setProvider} />
      <CodeBlock code={s.code} label={s.label} />
      <p className="muted">
        {api !== 'https://api.visualci.com' && (
          <>
            Set <span className="mono">VISUALCI_API_URL={api}</span> too.{' '}
          </>
        )}
        <a href={siteUrl(s.docs.includes('#') ? `/docs/ci/${s.docs}` : `/docs/ci/${s.docs}/`)}>{provider} guide</a>
      </p>
    </div>
  )
}

/** A project's CI snippet, the one setup shows, starting on its forge's provider: for the project's Tokens tab. */
export function ProjectCiSnippet({ forge }: { forge: string | null | undefined }) {
  const [provider, setProvider] = useState<Provider>(forgeProvider(forge))
  return <CiSnippet provider={provider} setProvider={setProvider} />
}

function AddToCi({ org, projects, byHand = false }: { org: string; projects: Org['projects']; byHand?: boolean }) {
  const [project, setProject] = useState(projects[0]?.slug ?? '')
  const [manual, setManual] = useState(byHand)
  if (!project) return <p className="muted">Install the GitHub App first: it makes a project for each repository.</p>
  return (
    <>
      {projects.length > 1 && (
        <div className="setup-row">
          <Select
            className="select-fit"
            aria-label="Project"
            value={project}
            options={projects.map((p) => ({ value: p.slug, label: p.name }))}
            onValueChange={setProject}
          />
        </div>
      )}
      <ProjectCiSetup org={org} project={project} manual={manual} setManual={setManual} />
    </>
  )
}

/** One project's way into CI: the prompt for a coding agent, or (`manual`) a token and the CI provider's snippet, with
 * a link to switch between them. The setup checklist shows it for the project picked, and an empty project's page for
 * that project. */
export function ProjectCiSetup({
  org,
  project,
  manual,
  setManual,
  hasToken = false,
}: {
  org: string
  project: string
  manual: boolean
  setManual: (manual: boolean) => void
  /** The project has a token already: offer a new one only for a CI that doesn't have it. */
  hasToken?: boolean
}) {
  if (manual) {
    return (
      <>
        <ManualCi key={project} org={org} project={project} hasToken={hasToken} />
        <button type="button" className="link-btn setup-manual-link" onClick={() => setManual(false)}>
          Use a coding agent instead
        </button>
      </>
    )
  }
  return (
    <>
      <CodeBlock
        code={setupPrompt(`${org}/${project}`, apiUrl(), mcpUrl())}
        label="Paste this into your coding agent"
        wrap
        onCopy={trackPromptCopied}
      />
      <button type="button" className="link-btn setup-manual-link" onClick={() => setManual(true)}>
        I’ll set it up myself
      </button>
    </>
  )
}

/** The manual way: a token to save as a CI secret, and the CI provider's snippet. */
function ManualCi({ org, project, hasToken }: { org: string; project: string; hasToken: boolean }) {
  const settings = useProject(org, project).data?.project
  const [chosen, setProvider] = useState<Provider | null>(null)
  const provider = chosen ?? forgeProvider(settings?.forge)
  const [token, setToken] = useState<string | null>(null)
  const create = useCreateToken(org, project)
  const s = SNIPPETS[provider]
  const createToken = () => create.mutate('CI', { onSuccess: ({ token }) => setToken(token) })
  // GitHub Actions signs in with the run's own ID token: no token to save. The snippet's `id-token: write` line says so
  // in its comment, so the step doesn't say it twice
  if (provider === 'GitHub Actions') return <CiSnippet provider={provider} setProvider={setProvider} />
  return (
    <>
      {!token && hasToken && (
        <p className="muted">
          Didn’t save the token?{' '}
          <button type="button" className="link-btn" disabled={create.isPending} onClick={createToken}>
            Create a new one
          </button>
        </p>
      )}
      {!token && !hasToken && (
        <div className="setup-row">
          <Button size="sm" variant="primary" loading={create.isPending} onClick={createToken}>
            Create a token
          </Button>
        </div>
      )}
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
      <CiSnippet provider={provider} setProvider={setProvider} />
    </>
  )
}

/** Reviewing: by the coding agent when one is connected, else by the person on the build's page. */
export function ReviewChanges({ org, projects, agent }: { org: string; projects: Org['projects']; agent: boolean }) {
  const built = projects.find((p) => p.last_build)
  return (
    <p className="muted">
      {agent ? (
        <>
          Your agent reviews each build with <span className="mono">get_build</span> and approves with{' '}
          <span className="mono">review</span>.{' '}
        </>
      ) : (
        <>Each build’s changes wait for you on its page: approve the ones you meant, and fix the code for the rest. </>
      )}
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
  creating,
  focus,
  installation,
}: {
  org: string
  data: Org
  onCreateProject?: () => void
  /** The by-hand create form is open below. */
  creating?: boolean
  /** The step to open; else the next one. */
  focus?: SetupStepKey
  /** The installation just set up, to say what it did. */
  installation?: string
}) {
  const update = useUpdateSetup(org)
  const setup = data.setup
  // A project made by hand needs no App: the step after it opens, not the install
  const byHandNext =
    setup.next === 'install_github_app' && data.projects.length > 0
      ? setup.steps.find((s) => s.key !== 'install_github_app' && !s.done)?.key
      : undefined
  const [open, setOpen] = useState<SetupStepKey | null>(focus ?? byHandNext ?? setup.next)
  // Skipping the coding agent opens the CI step on its hand setup: someone without an agent has nothing to paste a prompt into
  // (also when the CI step is asked for straight away by someone with no agent connected)
  const [byHand, setByHand] = useState(focus === 'add_to_ci' && !setup.steps.find((s) => s.key === 'connect_agent')?.done)
  const just = installation ? setup.github.find((g) => g.installation_id === installation)?.result : undefined
  const body: Record<SetupStepKey, ReactNode> = {
    install_github_app: <InstallGithubApp org={org} data={data} onCreateProject={onCreateProject} creating={creating} />,
    add_gitlab_project: <AddForgeProject org={org} />,
    add_forgejo_project: <AddForgeProject org={org} codeberg />,
    connect_agent: (
      <ConnectAgent
        onSkip={() => {
          setByHand(true)
          setOpen('add_to_ci')
        }}
      />
    ),
    add_to_ci: <AddToCi key={String(byHand)} org={org} projects={data.projects} byHand={byHand} />,
    review_changes: (
      <ReviewChanges org={org} projects={data.projects} agent={!!setup.steps.find((s) => s.key === 'connect_agent')?.done} />
    ),
  }
  const doneCount = setup.steps.filter((s) => s.done).length

  return (
    <section className="setup" aria-labelledby="setup-title">
      <div className="section-head">
        <h2 id="setup-title">
          Set up VisualCI <span className="muted setup-count">{doneCount} of {setup.steps.length}</span>
        </h2>
        {data.role === 'admin' && (
          <Button size="sm" variant="ghost" loading={update.isPending} onClick={() => update.mutate(false)}>
            Hide
          </Button>
        )}
      </div>
      {just && (
        <p className="setup-landed" role="status">
          VisualCI is set up for <strong>{just.account_login}</strong>.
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
      <RequestLink />
    </section>
  )
}
