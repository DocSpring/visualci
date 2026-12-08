import { useState } from 'react'
import { GitlabLogoIcon, TrashIcon } from '@phosphor-icons/react'
import { errorMessage } from '../api/client'
import { useGitlabInstances } from '../api/hooks'
import type { GitlabInstance } from '../api/types'
import { LinkForgeButton } from './LinkForgeButton'
import { Button, CopyButton, Field, Help } from './ui'
import { Tooltip } from './Tooltip'

/** An organization's self-managed GitLab instances: everyone can link their account there; admins add and remove them. */
export function GitlabInstances({ org, instances, isAdmin }: { org: string; instances: GitlabInstance[]; isAdmin: boolean }) {
  const api = useGitlabInstances(org)
  const [adding, setAdding] = useState(false)
  const [form, setForm] = useState({ base_url: '', client_id: '', client_secret: '' })
  if (!instances.length && !isAdmin) return null
  return (
    <section className="gitlab-instances">
      <div className="section-head">
        <h2>
          Your GitLab{' '}
          <Help label="About self-managed GitLab">
            For a GitLab you run yourself. People sign in with their account there, and their access to this
            organization follows their role on its projects. Projects there link with an access token.
          </Help>
        </h2>
        {isAdmin && !adding && (
          <div className="section-actions">
            <Button size="sm" variant="secondary" onClick={() => setAdding(true)}>
              Add your GitLab
            </Button>
          </div>
        )}
      </div>
      {instances.map((i) => (
        <div key={i.id} className="instance">
          <div className="instance-head">
            <GitlabLogoIcon size={16} aria-hidden />
            <strong className="mono">{i.base_url.replace(/^https?:\/\//, '')}</strong>
            <LinkForgeButton forge={`gitlab-${i.id}`} returnTo={`/${org}`}>
              Link your account there
            </LinkForgeButton>
            {isAdmin && (
              <Tooltip content="Remove this GitLab. Projects linked to it can no longer reach it.">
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
                setForm({ base_url: '', client_id: '', client_secret: '' })
              },
            })
          }}
        >
          <p className="hint">
            In your GitLab, create an application (<strong>Admin area → Applications</strong>, or a group’s{' '}
            <strong>Settings → Applications</strong>) named VisualCI, confidential, with the scopes{' '}
            <code>read_user</code> and <code>read_api</code>. Give it any callback for now: once it’s added here,
            VisualCI shows the callback URL to set.
          </p>
          <Field label="GitLab URL" htmlFor="gl-url">
            <input
              id="gl-url"
              className="input mono"
              required
              placeholder="https://gitlab.example.com"
              value={form.base_url}
              onChange={(e) => setForm({ ...form, base_url: e.target.value })}
            />
          </Field>
          <Field label="Application ID" htmlFor="gl-id">
            <input
              id="gl-id"
              className="input mono"
              required
              autoComplete="off"
              value={form.client_id}
              onChange={(e) => setForm({ ...form, client_id: e.target.value })}
            />
          </Field>
          <Field label="Secret" htmlFor="gl-secret" hint="Stored encrypted. VisualCI never shows it again.">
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
