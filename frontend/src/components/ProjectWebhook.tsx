import { useState } from 'react'
import { useUpdateProject } from '../api/hooks'
import { errorMessage } from '../api/client'
import type { ProjectWebhook as Hook } from '../api/project-settings-types'
import { siteUrl } from '../lib/hosts'
import { timeAgo } from '../lib/format'
import { toast } from './Toast'
import { Button, Field, Help } from './ui'
import './project-webhook.css'

/** The last delivery's result, said plainly, and whether it's a failure: "Delivered: build.completed, HTTP 200, 5 minutes ago". */
export function lastDelivery(last: NonNullable<Hook['last_delivery']>): { text: string; failed: boolean } {
  const status = last.response_status ? `HTTP ${last.response_status}` : (last.error ?? 'no answer')
  switch (last.state) {
    case 'sent':
      return { text: `Delivered: ${last.event}, ${status}, ${timeAgo(last.sent_at ?? last.at)}`, failed: false }
    case 'pending':
      return { text: `Not accepted yet: ${last.event}, ${status}. Tried ${last.attempts} of 5 times; trying again soon.`, failed: true }
    case 'failed':
      return { text: `Failed: ${last.event}, ${status} after ${last.attempts} attempts, ${timeAgo(last.at)}. VisualCI stopped trying it.`, failed: true }
    case 'skipped':
      return { text: `Not sent: ${last.event}, ${last.error ?? 'the webhook was removed'}.`, failed: false }
  }
}

/** The project's webhook: VisualCI posts its builds' events to a URL, signed with a secret only the team knows. */
export function ProjectWebhook({ org, project, hook }: { org: string; project: string; hook: Hook | null }) {
  const update = useUpdateProject(org, project)
  const [url, setUrl] = useState(hook?.url ?? '')
  const [secret, setSecret] = useState('')
  const save = (change: { webhook_url: string; webhook_secret?: string }, done: string) =>
    update.mutate(change, {
      onSuccess: (settings) => {
        setSecret('')
        setUrl(settings.webhook?.url ?? '')
        toast(done)
      },
    })
  const last = hook?.last_delivery ? lastDelivery(hook.last_delivery) : null
  return (
    <section className="project-webhook" aria-labelledby="webhook-title">
      <div className="project-webhook-head">
        <h2 id="webhook-title">
          Webhook{' '}
          <Help label="About the webhook">
            VisualCI posts build.waiting and build.completed to this URL as JSON, signed with the secret (HMAC-SHA256 in
            X-VisualCI-Signature-256), and tries five times until it answers 2xx.
          </Help>
        </h2>
        <a href={siteUrl('/docs/reference/webhooks/')}>Docs</a>
      </div>
      <form
        className="settings-group"
        onSubmit={(e) => {
          e.preventDefault()
          save({ webhook_url: url, ...(secret ? { webhook_secret: secret } : {}) }, 'Webhook saved')
        }}
      >
        <Field label="URL" htmlFor="s-webhook-url" hint="An https:// address VisualCI can reach on the internet.">
          <input
            id="s-webhook-url"
            className="input mono"
            type="url"
            required
            placeholder="https://hooks.example.com/visualci"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
          />
        </Field>
        <Field
          label="Secret"
          htmlFor="s-webhook-secret"
          hint="At least 16 characters. Stored encrypted and never shown again: check each delivery's signature with it."
        >
          <input
            id="s-webhook-secret"
            className="input mono"
            type="password"
            autoComplete="off"
            required={!hook?.secret_set}
            minLength={16}
            placeholder={hook?.secret_set ? 'Set and hidden. Type a new one to replace it' : ''}
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
          />
        </Field>
        {hook && (
          <dl className="kv">
            <dt>Last delivery</dt>
            <dd className={last?.failed ? 'field-error' : undefined}>{last ? last.text : 'None yet'}</dd>
          </dl>
        )}
        {update.isError && <p className="field-error">{errorMessage(update.error)}</p>}
        <div className="project-webhook-actions">
          <Button type="submit" loading={update.isPending}>
            {hook ? 'Save webhook' : 'Add webhook'}
          </Button>
          {hook && (
            <Button type="button" variant="secondary" disabled={update.isPending} onClick={() => save({ webhook_url: '' }, 'Webhook removed')}>
              Remove
            </Button>
          )}
        </div>
      </form>
    </section>
  )
}
