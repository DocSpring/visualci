import { useState } from 'react'
import { useUpdateProject } from '../api/hooks'
import { errorMessage } from '../api/client'
import type { ProjectWebhook as Hook } from '../api/project-settings-types'
import { timeAgo } from '../lib/format'
import { toast } from './Toast'
import { Button, Field } from './ui'
import './project-webhook.css'

/** What happened to the last delivery, in a line: "build.waiting, delivered 3 minutes ago (HTTP 200)". */
export function lastDelivery(last: NonNullable<Hook['last_delivery']>): string {
  const status = last.response_status ? ` (HTTP ${last.response_status})` : ''
  switch (last.state) {
    case 'sent':
      return `${last.event}, delivered ${timeAgo(last.sent_at ?? last.at)}${status}`
    case 'pending':
      return `${last.event}, not accepted yet${status}: tried ${last.attempts} of 5 times, trying again soon`
    case 'failed':
      return `${last.event}, failed after ${last.attempts} attempts: ${last.error ?? 'no answer'}`
    case 'skipped':
      return `${last.event}, not sent: ${last.error ?? 'the webhook was removed'}`
  }
}

/** The project's webhook: VisualCI posts its builds' events to a URL, signed with a secret only the team knows. */
export function ProjectWebhook({ org, project, hook }: { org: string; project: string; hook: Hook | null }) {
  const update = useUpdateProject(org, project)
  const [url, setUrl] = useState(hook?.url ?? '')
  const [secret, setSecret] = useState('')
  const save = (change: { webhook_url: string; webhook_secret?: string }, done: string) =>
    update.mutate(change, {
      onSuccess: () => {
        setSecret('')
        toast(done)
      },
    })
  return (
    <section className="project-webhook" aria-labelledby="webhook-title">
      <h2 id="webhook-title">Webhook</h2>
      <p className="hint">
        VisualCI posts <code className="mono">build.waiting</code> and <code className="mono">build.completed</code> to
        this URL as JSON, signed with your secret in <code className="mono">X-VisualCI-Signature-256</code> (HMAC-SHA256,
        as GitHub signs its webhooks).
      </p>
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
            placeholder={hook?.secret_set ? 'Set. Type a new one to replace it' : ''}
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
          />
        </Field>
        {hook?.last_delivery && <p className="hint">Last delivery: {lastDelivery(hook.last_delivery)}.</p>}
        {update.isError && <p className="field-error">{errorMessage(update.error)}</p>}
        <div className="project-webhook-actions">
          <Button type="submit" loading={update.isPending}>
            {hook ? 'Save webhook' : 'Add webhook'}
          </Button>
          {hook && (
            <Button
              type="button"
              variant="secondary"
              disabled={update.isPending}
              onClick={() => {
                setUrl('')
                save({ webhook_url: '' }, 'Webhook removed')
              }}
            >
              Remove
            </Button>
          )}
        </div>
      </form>
    </section>
  )
}
