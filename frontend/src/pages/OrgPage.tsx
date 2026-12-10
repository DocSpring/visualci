import { useState } from 'react'
import { Link, getRouteApi, useNavigate } from '@tanstack/react-router'
import { GearSixIcon, PlusIcon } from '@phosphor-icons/react'
import { useCreateProject, useMe, useOrg } from '../api/hooks'
import { CreateForm } from '../components/CreateForm'
import { HeardAboutCard } from '../components/HeardAboutCard'
import { roleLabel } from '../components/roles'
import { GitlabInstances } from '../components/GitlabInstances'
import { eager, soon, useLoaded } from '../lib/eager'
import { isSetUp, markSetUp, offersLinkHint } from '../lib/newcomer'
import { QueryState } from '../components/QueryState'
import { OrgSkeleton } from '../components/PageSkeletons'
import { Ago, BuildResult, Button, Empty, StatCounts } from '../components/ui'
import { n } from '../lib/format'
import { Hint, Tooltip } from '../components/Tooltip'
import { BranchName } from '../components/BranchName'
import { forgeLabel } from '../lib/forges'
import '../components/build-rows.css'

// The setup checklist (with the CI docs it quotes) shows only until an organization is set up: out of every page's
// script, its module loading from here on for a newcomer (lib/eager, lib/newcomer), else when a page shows it
const setupModule = soon(() => import('../components/SetupChecklist'), !isSetUp())
const SetupChecklist = eager(setupModule, (m) => m.SetupChecklist)

const route = getRouteApi('/_app/$org')

export function OrgPage() {
  const { org } = route.useParams()
  const { setup: focus, installation } = route.useSearch()
  const q = useOrg(org)
  const create = useCreateProject(org)
  const navigate = useNavigate()
  const [creating, setCreating] = useState(false)
  const me = useMe()
  const setupLoaded = useLoaded(setupModule, q.data?.setup.shown ?? false)

  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} skeleton={<OrgSkeleton />} />
  // A newcomer's first screen draws whole: on a cold load the checklist's module can arrive a round trip after the
  // organization (1.1 s on Fast 3G), and the page would draw, then push down under it
  if (q.data.setup.shown && !setupLoaded) return <OrgSkeleton />
  const o = q.data
  if (o.projects.length > 0) markSetUp()
  const canCreate = o.role === 'admin'
  // Shown until it's complete, unless an admin chose otherwise (its Hide, or Settings' toggle)
  const showSetup = o.setup.shown
  const appInstalled = o.setup.steps.some((s) => (s.key === 'install_github_app' || s.key === 'add_gitlab_project') && s.done)
  // Signed in only with GitLab: the first step is a GitLab project, never the GitHub App
  const gitlabFirst = o.setup.steps.some((s) => s.key === 'add_gitlab_project')
  const identities = me.data?.user.identities ?? []
  const linkHint = me.data != null && offersLinkHint(identities.length, me.data.organizations.length, o.projects.length)

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>{o.name}</h1>
          <p className="muted">
            <span className="mono">{o.slug}</span> · your role: {roleLabel(o.role)}
          </p>
        </div>
        <Tooltip content="Your plan, usage and billing." side="bottom">
        <Link to="/$org/billing" params={{ org }} className="balance-chip">
          <span className="muted">{o.usage.plan.name}</span>
          <span className="mono balance-chip-num">
            {n(o.usage.credits_this_month)} / {n(o.usage.included_credits)}
          </span>
          <span className="muted">credits this month</span>
        </Link>
        </Tooltip>
      </div>

      {showSetup && (
        <SetupChecklist
          key={`${focus ?? ''}-${installation ?? ''}`}
          org={org}
          data={o}
          focus={focus}
          installation={installation}
          onCreateProject={canCreate ? () => setCreating(true) : undefined}
        />
      )}

      <section>
        <div className="section-head">
          <h2>Projects</h2>
          <div className="section-actions">
            {canCreate && o.setup.github.length > 0 && (
              <Link to="/$org/repositories" params={{ org }} className="btn btn-sm">
                <PlusIcon size={14} weight="bold" /> Add repositories
              </Link>
            )}
            {canCreate && !creating && o.projects.length > 0 && (
              <Button size="sm" variant="ghost" onClick={() => setCreating(true)}>
                <PlusIcon size={14} weight="bold" /> New project
              </Button>
            )}
            {/* On a phone the label is hidden and the gear stays: still named "Settings" for screen readers */}
            <Tooltip content="The organization's settings: members, defaults and connected accounts.">
              <Link to="/$org/settings" params={{ org }} className="btn btn-sm btn-ghost settings-btn">
                <GearSixIcon size={14} weight="bold" aria-hidden />
                <span className="settings-btn-label">Settings</span>
              </Link>
            </Tooltip>
          </div>
        </div>

        {creating && (
          <div className="panel">
            <CreateForm
              idPrefix="project"
              submitLabel="Create project"
              namePlaceholder="PDF acceptance"
              slugPrefix={`app.visualci.com/${org}/`}
              pending={create.isPending}
              error={create.error}
              onCancel={() => setCreating(false)}
              onSubmit={(v) =>
                create.mutate(v, {
                  onSuccess: ({ slug }) =>
                    navigate({ to: '/$org/$project', params: { org, project: slug }, search: { tab: 'tokens' } }),
                })
              }
            />
          </div>
        )}

        {o.projects.length === 0 && !creating ? (
          // The GitHub App makes the projects: the empty state points at the same step as the checklist, and the
          // hand-made path stays a small link (in the checklist's first step, or here when the checklist is hidden)
          <Empty title="No projects yet">
            {gitlabFirst ? (
              showSetup ? (
                <p className="muted">Your GitLab projects show here once you add them.</p>
              ) : (
                <>
                  <p className="muted">Add a GitLab project to test: paste its address.</p>
                  <Link to="/$org/repositories" params={{ org }} className="btn btn-primary">
                    Add a GitLab project
                  </Link>
                </>
              )
            ) : o.setup.github.length > 0 ? (
              <>
                <p className="muted">The GitHub App is installed. Pick the repositories to test: each one becomes a project.</p>
                <Link to="/$org/repositories" params={{ org }} className="btn btn-primary">
                  Pick repositories
                </Link>
              </>
            ) : showSetup ? (
              // The checklist's first step already offers the install: one action on the page
              <p className="muted">Pick repositories after installing the GitHub App.</p>
            ) : (
              <>
                <p className="muted">Install the GitHub App, then pick the repositories to test: each one becomes a project.</p>
                <a className="btn btn-primary" href={o.setup.install_url}>
                  Install on GitHub
                </a>
              </>
            )}
            {canCreate && !showSetup && !gitlabFirst && (
              <p className="muted">
                Not on GitHub?{' '}
                <button type="button" className="link-btn" onClick={() => setCreating(true)}>
                  Create a project by hand
                </button>
                .
              </p>
            )}
            {linkHint && (
              <p className="muted">
                <Hint
                  className="link-btn"
                  label="Already use VisualCI with another sign-in?"
                  content={`Sign out, sign in the way you did before, then link this ${forgeLabel(identities[0].forge)} account on your account page. Everything stays in one account.`}
                >
                  Already use VisualCI with another sign-in?
                </Hint>
              </p>
            )}
          </Empty>
        ) : (
          <div className="table-wrap">
            <table className="tbl build-rows">
              <thead>
                <tr>
                  <th>Project</th>
                  <th>Last build</th>
                  <th>Result</th>
                  <th className="hide-sm">Snapshots</th>
                  <th className="num">When</th>
                </tr>
              </thead>
              <tbody>
                {o.projects.map((p) => {
                  const b = p.last_build
                  return (
                    <tr key={p.slug} className="row-clickable">
                      <td className="bt-title">
                        <Link to="/$org/$project" params={{ org, project: p.slug }} className="cell-link row-cover">
                          <strong>{p.name}</strong>
                          {p.name !== p.slug && <span className="mono muted"> {p.slug}</span>}
                        </Link>
                      </td>
                      {b ? (
                        <>
                          <td className="bt-sub">
                            <Link
                              to="/$org/$project/builds/$number"
                              params={{ org, project: p.slug, number: b.number }}
                              className="mono"
                            >
                              #{b.number}
                            </Link>{' '}
                            <BranchName branch={b.branch} queuedPr={b.queued_pr} muted />
                          </td>
                          <td className="bt-result">
                            <BuildResult build={b} />
                          </td>
                          <td className="hide-sm">
                            <StatCounts stats={b.stats} limit={2} />
                          </td>
                          <td className="num muted nowrap bt-when">
                            <Ago at={b.created_at} />
                          </td>
                        </>
                      ) : (
                        <td colSpan={4} className="muted bt-sub">
                          No builds yet
                        </td>
                      )}
                    </tr>
                  )
                })}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {/* "How did you hear about VisualCI?" below the projects, once the GitHub App is installed (the first step comes
          first) and only until the organization has its first project: a returning person with projects never sees
          it. Answered or skipped, it's gone for good. */}
      {me.data?.heard_about_pending &&
        me.data.heard_about_options &&
        appInstalled &&
        o.projects.length === 0 && <HeardAboutCard options={me.data.heard_about_options} />}

      {(o.gitlab_instances_enabled || (o.gitlab_instances ?? []).length > 0) && (
        <GitlabInstances org={org} instances={o.gitlab_instances ?? []} isAdmin={o.role === 'admin' && o.gitlab_instances_enabled} />
      )}
    </div>
  )
}
