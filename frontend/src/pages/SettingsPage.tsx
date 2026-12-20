import { useState } from 'react'
import { Link, getRouteApi, useNavigate } from '@tanstack/react-router'
import { ArrowSquareOutIcon, GithubLogoIcon } from '@phosphor-icons/react'
import { errorMessage } from '../api/client'
import { useLeaveOrg, useOrg, useUpdateOrg, useUpdateSetup } from '../api/hooks'
import type { Org } from '../api/types'
import { Members } from '../components/Members'
import { QueryState } from '../components/QueryState'
import { Button, CopyButton, Field, Help } from '../components/ui'
import { BillingEmail } from './BillingPage'
import { githubManageUrl, leaveRefusal, parseThreshold } from '../lib/orgSettings'
import { ComparisonCards } from '../components/ComparisonCards'
import { GitlabInstances } from '../components/GitlabInstances'
import { n } from '../lib/format'

const route = getRouteApi('/_app/$org/settings')

/** An organization's settings: every member reads them, its admins change them. */
export function SettingsPage() {
  const { org } = route.useParams()
  const { gitlab } = route.useSearch()
  const q = useOrg(org)
  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const o = q.data
  const admin = o.role === 'admin'
  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>Settings</h1>
          {!admin && <p className="muted">Only admins can change these.</p>}
        </div>
      </div>
      <div className="org-settings">
        <General key={`general-${o.name}`} org={o} admin={admin} />
        <GettingStarted org={o} admin={admin} />
        <Members org={org} members={o.members} invitations={o.invitations} isAdmin={admin} />
        <Github org={o} admin={admin} />
        <GitlabInstances
          org={org}
          instances={o.gitlab_instances ?? []}
          isAdmin={admin && o.gitlab_instances_enabled}
          prefill={admin ? gitlab : undefined}
        />
        <ProjectDefaults key={`defaults-${o.project_defaults.threshold}-${o.project_defaults.comment_when_unchanged}`} org={o} admin={admin} />
        {admin && <BillingEmail key={`billing-${o.billing_email ?? ''}`} org={o.slug} current={o.billing_email} />}
        <DangerZone org={o} />
      </div>
    </div>
  )
}

function General({ org, admin }: { org: Org; admin: boolean }) {
  const update = useUpdateOrg(org.slug)
  const [name, setName] = useState(org.name)
  const dirty = name.trim() !== org.name
  return (
    <section aria-labelledby="general">
      <div className="section-head">
        <h2 id="general">General</h2>
      </div>
      <form
        className="settings-fields"
        onSubmit={(e) => {
          e.preventDefault()
          update.mutate({ name: name.trim() })
        }}
      >
        <Field label="Display name" htmlFor="org-name" error={update.isError ? errorMessage(update.error) : null}>
          <div className="input-row">
            <input
              id="org-name"
              className="input"
              required
              maxLength={100}
              readOnly={!admin}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
            {admin && (
              <Button type="submit" disabled={!dirty || !name.trim()} loading={update.isPending}>
                Save
              </Button>
            )}
          </div>
        </Field>
      </form>
      <div className="settings-fields">
        {admin ? (
          <Slug key={org.slug} org={org} />
        ) : (
          <div className="field">
            <span className="field-label">
              <span id="org-slug-label">Slug</span>
              <Help label="About the slug">Part of every address and project name: {org.slug}/project.</Help>
            </span>
            <div className="input-row">
              <code className="mono settings-value" aria-labelledby="org-slug-label">
                {org.slug}
              </code>
              <CopyButton text={org.slug} />
            </div>
          </div>
        )}
      </div>
    </section>
  )
}

/** The slug, for admins to change. The old one keeps working: its pages and galleries redirect here. */
function Slug({ org }: { org: Org }) {
  const update = useUpdateOrg(org.slug)
  const navigate = useNavigate()
  const [slug, setSlug] = useState(org.slug)
  const next = slug.trim()
  const dirty = next !== org.slug
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        update.mutate({ slug: next }, { onSuccess: () => navigate({ to: '/$org/settings', params: { org: next } }) })
      }}
    >
      <Field
        label="Slug"
        hint={
          <>
            Part of every address and project name: {org.slug}/project. After a change, old addresses redirect and old
            project names keep working.
          </>
        }
        htmlFor="org-slug"
        error={update.isError ? errorMessage(update.error) : null}
      >
        <div className="input-row">
          <input
            id="org-slug"
            className="input mono"
            required
            maxLength={60}
            pattern="[a-z0-9-]+"
            value={slug}
            onChange={(e) => setSlug(e.target.value.toLowerCase())}
          />
          <CopyButton text={org.slug} />
          <Button type="submit" disabled={!dirty || !next} loading={update.isPending}>
            Change
          </Button>
        </div>
      </Field>
    </form>
  )
}

function GettingStarted({ org, admin }: { org: Org; admin: boolean }) {
  const update = useUpdateSetup(org.slug)
  // The box follows the click at once; a refusal puts it back
  const [choice, setChoice] = useState<boolean | null>(null)
  return (
    <section aria-labelledby="getting-started">
      <div className="section-head">
        <h2 id="getting-started">Getting started</h2>
      </div>
      <label className="check">
        <input
          type="checkbox"
          checked={choice ?? org.setup.shown}
          disabled={!admin || update.isPending}
          onChange={(e) => {
            setChoice(e.target.checked)
            update.mutate(e.target.checked, { onSettled: () => setChoice(null) })
          }}
        />
        <span>
          <strong>
            Show getting started steps{' '}
            <Help label="About the getting started steps">
              The setup checklist on the organization’s page, for everyone in it. It shows until a build is approved.
            </Help>
          </strong>
          <span className="muted">
            {org.setup.steps.filter((s) => s.done).length} of {org.setup.steps.length} done
          </span>
        </span>
      </label>
      {update.isError && <p className="field-error">{errorMessage(update.error)}</p>}
    </section>
  )
}

function Github({ org, admin }: { org: Org; admin: boolean }) {
  const installs = org.github_installations
  return (
    <section aria-labelledby="github-title" id="github">
      <div className="section-head">
        <h2 id="github-title">GitHub</h2>
        {admin && (
          <a href="/github/install/another" className="btn btn-sm">
            <GithubLogoIcon size={14} aria-hidden /> Add a GitHub organization
          </a>
        )}
      </div>
      {installs.length === 0 ? (
        <p className="muted">
          The GitHub App isn’t installed for this organization.
          {admin && (
            <>
              {' '}
              No App?{' '}
              <Link to="/$org" params={{ org: org.slug }} search={{ create: true }} className="link-btn">
                Create a project by hand
              </Link>
              .
            </>
          )}
        </p>
      ) : (
        <div className="table-wrap">
          <table className="tbl">
            <thead>
              <tr>
                <th>Account</th>
                <th className="num">
                  <span className="sr-only">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {installs.map((i) => (
                <tr key={i.installation_id}>
                  <td>
                    <strong>{i.account_login}</strong>
                    <span className="muted install-meta">
                      {i.account_type === 'Organization' ? 'Organization' : 'Personal account'} ·{' '}
                      {i.repositories === 1 ? '1 repository' : `${n(i.repositories)} repositories`}
                      {i.suspended && ' · suspended'}
                    </span>
                  </td>
                  <td className="num">
                    <a href={githubManageUrl(i)} className="btn btn-sm btn-ghost" target="_blank" rel="noreferrer">
                      Manage on GitHub <ArrowSquareOutIcon size={13} aria-hidden />
                    </a>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  )
}

function ProjectDefaults({ org, admin }: { org: Org; admin: boolean }) {
  const update = useUpdateOrg(org.slug)
  const d = org.project_defaults
  const [custom, setCustom] = useState(d.threshold !== null)
  const [threshold, setThreshold] = useState(String(d.threshold ?? 0.05))
  const [comment, setComment] = useState(d.comment_when_unchanged)
  const parsed = custom ? parseThreshold(threshold) : null
  const invalid = custom && parsed === null
  const dirty = parsed !== d.threshold || comment !== d.comment_when_unchanged
  return (
    <section aria-labelledby="project-defaults">
      <div className="section-head">
        <h2 id="project-defaults">
          Project defaults <Help label="About project defaults">New projects start with these. Existing projects keep their own.</Help>
        </h2>
      </div>
      <form
        className="settings-fields"
        onSubmit={(e) => {
          e.preventDefault()
          if (invalid) return
          const comparison = parsed === null ? { project_default_diff_options: true } : { project_threshold: parsed }
          update.mutate({ ...comparison, project_comment_when_unchanged: comment })
        }}
      >
        <fieldset className="settings-plain" disabled={!admin}>
          <ComparisonCards name="default-comparison" custom={custom} onChange={setCustom} />
          {custom && (
            <Field
              label="Threshold"
              htmlFor="default-threshold"
              hint="0 compares exactly; above 0 is a colour threshold."
              error={threshold !== '' && parsed === null ? 'From 0 to 1.' : null}
            >
              <input
                id="default-threshold"
                className="input mono input-short"
                type="number"
                min={0}
                max={1}
                step="any"
                required
                value={threshold}
                onChange={(e) => setThreshold(e.target.value)}
              />
            </Field>
          )}
          <label className="check">
            <input type="checkbox" checked={comment} onChange={(e) => setComment(e.target.checked)} />
            <span>
              <strong>Comment on pull requests when nothing changed</strong>
            </span>
          </label>
        </fieldset>
        {admin && (
          <div className="form-actions">
            <Button type="submit" disabled={!dirty || invalid} loading={update.isPending}>
              Save
            </Button>
            {update.isError && <span className="field-error">{errorMessage(update.error)}</span>}
          </div>
        )}
      </form>
    </section>
  )
}

function DangerZone({ org }: { org: Org }) {
  const leave = useLeaveOrg(org.slug)
  const navigate = useNavigate()
  const [confirming, setConfirming] = useState(false)
  const refusal = leaveRefusal(org)
  return (
    <section aria-labelledby="danger-zone" className="danger-zone">
      <div className="section-head">
        <h2 id="danger-zone">Danger zone</h2>
      </div>
      <div className="danger-row">
        <span className="danger-text">
          <strong>Leave {org.name}</strong>
          {refusal && <span className="muted">{refusal}</span>}
        </span>
        {confirming ? (
          <span className="confirm">
            <Button
              size="sm"
              variant="danger"
              loading={leave.isPending}
              onClick={() => leave.mutate(undefined, { onSuccess: () => navigate({ to: '/', search: { all: true } }) })}
            >
              Leave
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setConfirming(false)}>
              Stay
            </Button>
          </span>
        ) : (
          <Button size="sm" variant="danger" disabled={refusal !== null} onClick={() => setConfirming(true)}>
            Leave organization
          </Button>
        )}
      </div>
      {leave.isError && <p className="field-error">{errorMessage(leave.error)}</p>}
      <p className="muted">
        To delete the organization, email <a href="mailto:support@visualci.com">support@visualci.com</a>.
      </p>
    </section>
  )
}
