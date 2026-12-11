import { useEffect, useRef, useState } from 'react'
import { GitBranchIcon, GitlabLogoIcon, TrashIcon } from '@phosphor-icons/react'
import { errorMessage } from '../api/client'
import { useGitlabInstances } from '../api/hooks'
import type { GitlabInstance } from '../api/types'
import { LinkForgeButton } from './LinkForgeButton'
import { Button, CopyButton, Field, Help } from './ui'
import { Select } from './Select'
import { Tooltip } from './Tooltip'

/**
 * An organization's own GitLab and Forgejo servers, in its settings: everyone can link their account there; admins add
 * and remove them. `prefill`, a server's address from Add a project, opens the form with it filled in.
 */
export function GitlabInstances({
  org,
  instances,
  isAdmin,
  prefill,
}: {
  org: string
  instances: GitlabInstance[]
  isAdmin: boolean
  prefill?: string
}) {
  const api = useGitlabInstances(org)
  const [adding, setAdding] = useState(!!prefill && isAdmin)
  const empty = { base_url: '', client_id: '', client_secret: '', forge: 'gitlab' as 'gitlab' | 'forgejo' }
  const [form, setForm] = useState({ ...empty, base_url: prefill ?? '' })
  const forgeName = form.forge === 'gitlab' ? 'GitLab' : 'Forgejo'
  const section = useRef<HTMLElement>(null)
  useEffect(() => {
    if (prefill) section.current?.scrollIntoView({ block: 'start' })
  }, [prefill])
  if (!instances.length && !isAdmin) return null
  return (
    <section className="gitlab-instances" id="gitlab" aria-labelledby="gitlab-title" ref={section}>
      <div className="section-head">
        <h2 id="gitlab-title">
          Your own GitLab or Forgejo{' '}
          <Help label="About your own servers">
            A GitLab, Forgejo or Gitea you run yourself. People sign in with their account there. Their role on its
            repositories sets their access here.
          </Help>
        </h2>
        {isAdmin && !adding && (
          <div className="section-actions">
            <Button size="sm" variant="secondary" onClick={() => setAdding(true)}>
              Add a server
            </Button>
          </div>
        )}
      </div>
      {instances.map((i) => (
        <div key={i.id} className="instance">
          <div className="instance-head">
            {i.forge === 'gitlab' ? <GitlabLogoIcon size={16} aria-hidden /> : <GitBranchIcon size={16} aria-hidden />}
            <strong className="mono">{i.base_url.replace(/^https?:\/\//, '')}</strong>
            <LinkForgeButton forge={`${i.forge}-${i.id}`} returnTo={`/${org}`}>
              Link your account there
            </LinkForgeButton>
            {isAdmin && (
              <Tooltip content="Remove this server. Projects linked to it can no longer reach it.">
                <button type="button" className="icon-btn" aria-label={`Remove ${i.base_url}`} onClick={() => api.remove.mutate(i.id)}>
                  <TrashIcon size={14} />
                </button>
              </Tooltip>
            )}
          </div>
          {isAdmin && (
            <dl className="kv">
              <dt>Callback URL</dt>
              <dd>
                <code className="mono">{i.callback_url}</code> <CopyButton text={i.callback_url} />
              </dd>
            </dl>
          )}
        </div>
      ))}
      {isAdmin && adding && (
        <form
          className="instance-form"
          onSubmit={(e) => {
            e.preventDefault()
            api.add.mutate(form, {
              onSuccess: () => {
                setAdding(false)
                setForm(empty)
              },
            })
          }}
        >
          <Field label="Server" htmlFor="gl-forge">
            <Select
              id="gl-forge"
              value={form.forge}
              onValueChange={(forge) => setForm({ ...form, forge })}
              options={[
                { value: 'gitlab', label: 'GitLab' },
                { value: 'forgejo', label: 'Forgejo or Gitea' },
              ]}
            />
          </Field>
          {form.forge === 'gitlab' ? (
            <p className="hint">
              In your GitLab, create an application (<strong>Admin area → Applications</strong>, or a group’s{' '}
              <strong>Settings → Applications</strong>) named VisualCI, confidential, with the scopes{' '}
              <code>read_user</code> and <code>read_api</code>. Give it any callback for now: once it’s added here,
              VisualCI shows the callback URL to set.
            </p>
          ) : (
            <p className="hint">
              In your Forgejo, create an OAuth2 application named VisualCI (<strong>Site administration →
              Integrations → Applications</strong>), confidential. Give it any redirect URI for now: once it’s added
              here, VisualCI shows the one to set.
            </p>
          )}
          <Field label={`${forgeName} URL`} htmlFor="gl-url">
            <input
              id="gl-url"
              className="input mono"
              required
              placeholder={form.forge === 'gitlab' ? 'https://gitlab.example.com' : 'https://git.example.com'}
              value={form.base_url}
              onChange={(e) => setForm({ ...form, base_url: e.target.value })}
            />
          </Field>
          <Field label={form.forge === 'gitlab' ? 'Application ID' : 'Client ID'} htmlFor="gl-id">
            <input
              id="gl-id"
              className="input mono"
              required
              autoComplete="off"
              value={form.client_id}
              onChange={(e) => setForm({ ...form, client_id: e.target.value })}
            />
          </Field>
          <Field label={form.forge === 'gitlab' ? 'Secret' : 'Client secret'} htmlFor="gl-secret" hint="Stored encrypted. VisualCI never shows it again.">
            <input
              id="gl-secret"
              className="input mono"
              type="password"
              required
              autoComplete="off"
              value={form.client_secret}
              onChange={(e) => setForm({ ...form, client_secret: e.target.value })}
            />
          </Field>
          <div className="form-actions">
            <Button type="submit" variant="primary" size="sm" loading={api.add.isPending}>
              Add
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setAdding(false)}>
              Cancel
            </Button>
          </div>
          {api.add.isError && <p className="field-error">{errorMessage(api.add.error)}</p>}
        </form>
      )}
      {api.remove.isError && <p className="field-error">{errorMessage(api.remove.error)}</p>}
    </section>
  )
}
