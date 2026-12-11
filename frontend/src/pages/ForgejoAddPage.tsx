import { useState } from 'react'
import { Link, useNavigate } from '@tanstack/react-router'
import { errorMessage } from '../api/client'
import { useAddForgejoProject } from '../api/gitlab'
import { useOrg } from '../api/hooks'
import { PickerHead } from '../components/PickerHead'
import { QueryState } from '../components/QueryState'
import { Button, Field } from '../components/ui'

/**
 * Add repositories, for Codeberg and Forgejo (sc-8518): one field, the repository's URL. It links at once when
 * VisualCI's bot can write to it and the person is its admin, and opens on its settings (the webhook is next).
 * Otherwise the error says what's missing (usually adding visualci as a collaborator), and Add tries again.
 */
export function ForgejoAddPage({ org, withOthers }: { org: string; withOthers: boolean }) {
  const navigate = useNavigate()
  const orgQ = useOrg(org)
  const add = useAddForgejoProject(org)
  const [url, setUrl] = useState('')
  const [token, setToken] = useState('')
  if (!orgQ.data) return <QueryState error={orgQ.error} isPending={orgQ.isPending} />
  const o = orgQ.data
  const host = /^https?:\/\/([^/@\s]+)\//i.exec(url.trim())?.[1]?.toLowerCase()
  const own = host ? (o.gitlab_instances ?? []).find((i) => i.forge === 'forgejo' && i.base_url.endsWith(`//${host}`)) : undefined
  const submit = (e: React.FormEvent) => {
    e.preventDefault()
    add.mutate(own ? { url: url.trim(), token: token.trim() } : { url: url.trim() }, {
      onSuccess: (r) => navigate({ to: '/$org/$project', params: { org, project: r.project }, search: { tab: 'settings' } }),
    })
  }
  return (
    <div className="page picker-page">
      <PickerHead org={org} orgName={o.name} title="Add a Codeberg repository">
        Paste its address. It becomes a project in {o.name}, with a VisualCI status on its pull requests.
      </PickerHead>
      <form className="panel gitlab-add" onSubmit={submit}>
        {own ? (
          <p className="hint">
            First add the user you made for VisualCI to the repository as a collaborator with Write access
            (<strong>Settings → Collaborators</strong>), then paste its token below.
          </p>
        ) : (
          <p className="hint">
            First add <strong className="mono">visualci</strong> to the repository as a collaborator with Write access
            (<strong>Settings → Collaborators</strong>).
          </p>
        )}
        <Field label="Repository URL" htmlFor="forgejo-url" error={add.error ? withSettingsLink(errorMessage(add.error), url) : null}>
          <input
            id="forgejo-url"
            className="input"
            autoComplete="off"
            spellCheck={false}
            placeholder="https://codeberg.org/owner/repository"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
          />
        </Field>
        {own && (
          <Field
            label="Access token"
            htmlFor="forgejo-token"
            hint="A token of the user you made for VisualCI, with write:repository, write:issue and read:user. Stored encrypted."
          >
            <input
              id="forgejo-token"
              className="input mono"
              type="password"
              autoComplete="off"
              value={token}
              onChange={(e) => setToken(e.target.value)}
            />
          </Field>
        )}
        <Button variant="primary" type="submit" loading={add.isPending} disabled={!url.trim() || (!!own && !token.trim())}>
          Add repository
        </Button>
      </form>
      {withOthers && (
        <p className="picker-switch">
          <Link to="/$org/repositories" params={{ org }} search={{}}>
            Add from GitHub or GitLab instead
          </Link>
        </p>
      )}
    </div>
  )
}

/** The server's "Add visualci as a collaborator…" (`forge::forgejo::install_hint`), with those words linking to the
 * repository's collaborator settings, from the URL the person pasted. */
function withSettingsLink(message: string, url: string) {
  const ask = 'Add visualci as a collaborator'
  const repository = /^https?:\/\/[^/@\s]+\/[^/?#\s]+\/[^/?#\s]+/i.exec(url.trim())?.[0]?.replace(/\.git$/i, '')
  const at = message.indexOf(ask)
  if (!repository || at < 0) return message
  return (
    <>
      {message.slice(0, at)}
      <a href={`${repository}/settings/collaboration`} target="_blank" rel="noreferrer">
        {ask}
      </a>
      {message.slice(at + ask.length)}
    </>
  )
}
