import { useState } from 'react'
import { useUpdateProject } from '../api/hooks'
import { errorMessage } from '../api/client'
import type { SlackWebhook } from '../api/project-settings-types'
import { siteUrl } from '../lib/hosts'
import { timeAgo } from '../lib/format'
import { toast } from './Toast'
import { Button, Field, Help } from './ui'
import './project-webhook.css'

/** The last reminder posted to Slack, said plainly, and whether it's a failure: "Posted 5 minutes ago". */
export function lastSlackPost(last: NonNullable<SlackWebhook['last_delivery']>): { text: string; failed: boolean } {
  const status = last.response_status ? `HTTP ${last.response_status}` : (last.error ?? 'no answer')
  switch (last.state) {
    case 'sent':
      return { text: `Posted ${timeAgo(last.sent_at ?? last.at)}`, failed: false }
    case 'pending':
      return { text: `Slack hasn't taken it yet (${status}). Tried ${last.attempts} of 5 times; trying again soon.`, failed: true }
    case 'failed':
      return { text: `Failed: ${status} after ${last.attempts} attempts, ${timeAgo(last.at)}. Check the URL in Slack.`, failed: true }
    case 'skipped':
      return { text: `Not posted: ${last.error ?? 'the Slack webhook was removed'}.`, failed: false }
  }
}

/** Review reminders: the people who can approve hear of a build that has waited 15 minutes, by email and in Slack. */
export function ReviewReminders({
  org,
  project,
  on,
  slack,
}: {
  org: string
  project: string
  on: boolean
  slack: SlackWebhook | null
}) {
  const update = useUpdateProject(org, project)
  const [url, setUrl] = useState('')
  const last = slack?.last_delivery ? lastSlackPost(slack.last_delivery) : null
  return (
    <section className="project-webhook" aria-labelledby="reminders-title">
      <div className="project-webhook-head">
        <h2 id="reminders-title">
          Review reminders{' '}
          <Help label="About review reminders">
            Emails the people who can approve, and posts to Slack, when a build’s changes wait 15 minutes. Once in 24
            hours per pull request.
          </Help>
        </h2>
        <a href={siteUrl('/docs/reference/review-reminders/')}>Docs</a>
      </div>
      <div className="settings-group">
        <label className="check">
          <input
            type="checkbox"
            checked={on}
            disabled={update.isPending}
            onChange={(e) =>
              update.mutate(
                { review_reminders: e.target.checked },
                { onSuccess: (s) => toast(s.review_reminders ? 'Review reminders on' : 'Review reminders off') },
              )
            }
          />
          <span>
            <strong>Remind reviewers of builds waiting 15 minutes</strong>
          </span>
        </label>
        <form
          className="review-reminders-slack"
          data-off={on ? undefined : ''}
          onSubmit={(e) => {
            e.preventDefault()
            update.mutate(
              { slack_webhook_url: url },
              {
                onSuccess: () => {
                  setUrl('')
                  toast('Slack webhook saved')
                },
              },
            )
          }}
        >
          {!on && <p className="hint">Reminders are off: nothing is posted.</p>}
          {/* A disabled fieldset turns off every control in it, the buttons included */}
          <fieldset className="review-reminders-fields" disabled={!on}>
          <Field
            label="Slack incoming webhook URL"
            htmlFor="s-slack-url"
            hint="Make one in Slack for the channel, and paste it here. Stored encrypted and never shown again."
          >
            <input
              id="s-slack-url"
              className="input mono"
              type="url"
              required
              autoComplete="off"
              placeholder={slack ? 'Paste a new one to replace it' : 'https://hooks.slack.com/services/…'}
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
          </Field>
          {slack && (
            <dl className="kv">
              <dt>Slack webhook</dt>
              <dd>
                ends in <span className="mono">{slack.url_ends_with}</span>
              </dd>
              <dt>Last post</dt>
              <dd className={last?.failed ? 'field-error' : undefined}>{last ? last.text : 'None yet'}</dd>
            </dl>
          )}
          {update.isError && <p className="field-error">{errorMessage(update.error)}</p>}
          <div className="project-webhook-actions">
            <Button type="submit" loading={update.isPending}>
              {slack ? 'Replace Slack webhook' : 'Add Slack webhook'}
            </Button>
            {slack && (
              <Button
                type="button"
                variant="secondary"
                disabled={update.isPending}
                onClick={() =>
                  update.mutate({ slack_webhook_url: '' }, { onSuccess: () => toast('Slack webhook removed') })
                }
              >
                Remove
              </Button>
            )}
          </div>
          </fieldset>
        </form>
      </div>
    </section>
  )
}
