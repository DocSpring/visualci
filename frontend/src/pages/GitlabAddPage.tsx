import { useState } from 'react'
import { Link, useNavigate } from '@tanstack/react-router'
import { errorMessage } from '../api/client'
import { useAddGitlabProject } from '../api/gitlab'
import { useOrg, useProject } from '../api/hooks'
import { GitlabWaiting } from '../components/GitlabWaiting'
import { PickerHead } from '../components/PickerHead'
import { QueryState } from '../components/QueryState'
import { Button, Field } from '../components/ui'

/**
 * Add repositories, for GitLab (sc-11968): one field, the project's URL. A project VisualCI's bot already reaches is
 * linked at once and opens on its settings (the webhook is next); otherwise the project waits here, `waiting`, for
 * the bot's invitation. Someone signed in only with GitLab gets this page in place of the GitHub picker.
 */
export function GitlabAddPage({ org, waiting, withGithub }: { org: string; waiting?: string; withGithub: boolean }) {
  const navigate = useNavigate()
  const orgQ = useOrg(org)
  const add = useAddGitlabProject(org)
  const waitingQ = useProject(org, waiting ?? '', { enabled: !!waiting })
  const [url, setUrl] = useState('')
  const [token, setToken] = useState('')
  // A GitLab the organization hasn't added, named by a submitted URL: offered to add, in place of an error
  const [unknownBase, setUnknownBase] = useState<string | null>(null)
  if (!orgQ.data || (waiting && waitingQ.isPending)) return <QueryState error={orgQ.error} isPending={orgQ.isPending || waitingQ.isPending} />
  const o = orgQ.data
  const pending = waiting ? waitingQ.data?.project.gitlab_pending_url : undefined
  const base = gitlabBase(url)
  const own = base ? (o.gitlab_instances ?? []).find((i) => i.base_url === base) : undefined
  const submit = (e: React.FormEvent) => {
    e.preventDefault()
    if (base && !own) {
      setUnknownBase(base)
      return
    }
    add.mutate(own ? { url: url.trim(), token: token.trim() } : { url: url.trim() }, {
      onSuccess: (r) =>
        r.state === 'linked'
          ? navigate({ to: '/$org/$project', params: { org, project: r.project }, search: { tab: 'settings' } })
          : navigate({ to: '/$org/repositories', params: { org }, search: { source: 'gitlab', waiting: r.project } }),
    })
  }
  return (
    <div className="page picker-page">
      {/* Waiting, the card names the one step left; before it, the page asks for the address */}
      <PickerHead org={org} orgName={o.name} title="Add a GitLab project">
        {waiting && pending ? null : (
          <>Paste its address. It becomes a project in {o.name}, with a VisualCI status on its merge requests.</>
        )}
      </PickerHead>
      {waiting && pending ? (
        <GitlabWaiting org={org} project={waiting} url={pending} />
      ) : unknownBase && unknownBase === base ? (
        <div className="panel gitlab-add">
          <p>
            <strong className="mono">{unknownBase.replace(/^https?:\/\//, '')}</strong> isn't connected to {o.name} yet.
            {o.role === 'admin' && o.gitlab_instances_enabled
              ? ' Add it once, then paste this address again.'
              : ' Ask an admin to add it in Settings.'}
          </p>
          <div className="form-actions">
            {o.role === 'admin' && o.gitlab_instances_enabled && (
              <Link to="/$org/settings" params={{ org }} search={{ gitlab: unknownBase }} className="btn btn-primary">
                Add this GitLab
              </Link>
            )}
            <Button variant="ghost" onClick={() => setUnknownBase(null)}>
              Use another address
            </Button>
          </div>
        </div>
      ) : (
        <form className="panel gitlab-add" onSubmit={submit}>
          <Field label="GitLab project URL" htmlFor="gitlab-url" error={add.error ? errorMessage(add.error) : null}>
            <input
              id="gitlab-url"
              className="input"
              autoComplete="off"
              spellCheck={false}
              placeholder="https://gitlab.com/group/project"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
          </Field>
          {own && (
            <Field
              label="Access token"
              htmlFor="gitlab-token"
              hint="A project or group access token from your GitLab: the api scope only, and the Developer role. Stored encrypted."
            >
              <input
                id="gitlab-token"
                className="input mono"
                type="password"
                autoComplete="off"
                placeholder="glpat-…"
                value={token}
                onChange={(e) => setToken(e.target.value)}
              />
            </Field>
          )}
          <Button variant="primary" type="submit" loading={add.isPending} disabled={!url.trim() || (!!own && !token.trim())}>
            Add project
          </Button>
        </form>
      )}
      {withGithub && (
        <p className="picker-switch">
          <Link to="/$org/repositories" params={{ org }} search={{}}>
            Pick a repository from GitHub instead
          </Link>
        </p>
      )}
    </div>
  )
}

/** The base URL of a project URL on a GitLab other than gitlab.com (`https://gitlab.example.com`), else null. */
function gitlabBase(input: string): string | null {
  const m = /^(https?):\/\/([^/@\s]+)\/[^\s]+\/[^\s]+/i.exec(input.trim())
  if (!m) return null
  const host = m[2].toLowerCase()
  if (/(^|\.)(gitlab|github)\.com$/.test(host) || !host.includes('.')) return null
  return `${m[1].toLowerCase()}://${host}`
}
