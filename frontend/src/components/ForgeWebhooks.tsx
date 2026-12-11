import { useAddGitlabWebhook } from '../api/hooks'
import { errorMessage } from '../api/client'
import { timeAgo } from '../lib/format'
import { Button, CopyButton, Help } from './ui'

/** A project's webhook as the server shows it: its URL, and its secret for admins. */
export type ForgeHook = { url: string; secret: string | null }

/** A GitLab project's webhook: working (a verified delivery, or VisualCI added it), or how to add it. Without it,
 * merged merge requests don't carry their approvals to the target branch. */
export function GitlabWebhook({
  org,
  project,
  hook,
  at,
  canEdit,
  viaToken,
}: {
  org: string
  project: string
  hook: ForgeHook
  at: string | null
  canEdit: boolean
  /** A project on the organization's own GitLab, reached with its access token rather than VisualCI's bot. */
  viaToken: boolean
}) {
  const add = useAddGitlabWebhook(org, project)
  return (
    <fieldset className="settings-group">
      {/* Its own heading, apart from the outgoing Webhook section below */}
      <legend>
        GitLab webhook{' '}
        <Help label="About the GitLab webhook">
          VisualCI’s webhook lets merged merge requests carry their approvals to the target branch.
        </Help>
      </legend>
      {at ? (
        <p className="hint">Set up, last confirmed {timeAgo(at)}.</p>
      ) : (
        <WebhookSteps
          hook={hook}
          where={
            <>
              In GitLab: <strong>Settings → Webhooks → Add new webhook</strong>
            </>
          }
          secretLabel="Secret token"
          trigger="Merge request events and push events"
        />
      )}
      {!at && canEdit && (
        <p className="hint">
          {viaToken
            ? 'Or give the access token the Maintainer role, and VisualCI adds it: '
            : 'Or make @visualci a Maintainer of the project, and VisualCI adds it: '}
          <Button type="button" size="sm" variant="secondary" loading={add.isPending} onClick={() => add.mutate()}>
            Set it up for me
          </Button>
        </p>
      )}
      {add.isError && <p className="field-error">{errorMessage(add.error)}</p>}
    </fieldset>
  )
}

/** What `?hook=` says after the one-click setup (`auth::forgejo_hooks`). */
const HOOK_OUTCOMES: Record<string, { text: string; error?: boolean }> = {
  added: { text: 'Webhook added. It shows as working once its test delivery arrives.' },
  'not-admin': { text: 'Only an admin of the repository can add its webhook. Ask one to click Add the webhook.', error: true },
  cancelled: { text: 'Nothing was added: the authorization was cancelled.', error: true },
  failed: { text: 'The webhook couldn’t be added. Add it by hand with the details below.', error: true },
}

/** A Forgejo repository's webhook (Codeberg, or the organization's own Forgejo): working, or one click to add it with
 * the admin's own permission, or the details to add it by hand. */
export function ForgejoWebhook({
  hook,
  at,
  setupUrl,
  outcome,
  name,
}: {
  hook: ForgeHook
  at: string | null
  /** Where an admin adds it in one click; null for anyone else. */
  setupUrl: string | null
  /** `?hook=` from coming back from the one-click setup. */
  outcome?: string
  /** Codeberg, or Forgejo. */
  name: string
}) {
  const said = outcome ? HOOK_OUTCOMES[outcome] : undefined
  return (
    <fieldset className="settings-group">
      <legend>
        {name} webhook{' '}
        <Help label={`About the ${name} webhook`}>
          VisualCI’s webhook lets merged pull requests carry their approvals to the target branch, and closes the builds
          of deleted branches.
        </Help>
      </legend>
      {said && <p className={said.error ? 'field-error' : 'hint'}>{said.text}</p>}
      {at ? (
        <p className="hint">Set up, last confirmed {timeAgo(at)}.</p>
      ) : (
        <>
          {setupUrl && (
            <p className="hint">
              {name} lets only a repository’s admins add webhooks.{' '}
              <a className="btn btn-sm btn-secondary" href={setupUrl}>
                Add the webhook
              </a>
            </p>
          )}
          <WebhookSteps
            hook={hook}
            where={
              <>
                {setupUrl ? 'Or by hand, in' : 'In'} {name}: <strong>Settings → Webhooks → Add webhook → Forgejo</strong>
              </>
            }
            secretLabel="Secret"
            trigger="Custom events: Pull request, and Delete"
          />
        </>
      )}
    </fieldset>
  )
}

/** Where to add a webhook by hand, and what to fill in. */
function WebhookSteps({
  hook,
  where,
  secretLabel,
  trigger,
}: {
  hook: ForgeHook
  where: React.ReactNode
  secretLabel: string
  trigger: string
}) {
  return (
    <div className="webhook-setup">
      <p className="hint">{where}</p>
      <dl className="kv">
        <dt>URL</dt>
        <dd>
          <code className="mono">{hook.url}</code> <CopyButton text={hook.url} />
        </dd>
        <dt>{secretLabel}</dt>
        <dd>
          {hook.secret ? (
            <>
              <code className="mono">{hook.secret}</code> <CopyButton text={hook.secret} />
            </>
          ) : (
            <span className="muted">An admin of this project can see it.</span>
          )}
        </dd>
        <dt>Trigger</dt>
        <dd>{trigger}</dd>
      </dl>
    </div>
  )
}
