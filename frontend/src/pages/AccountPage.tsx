import { forgeLabel } from '../lib/forges'
import { useState } from 'react'
import { TrashIcon } from '@phosphor-icons/react'
import {
  type Connection,
  useConnections,
  useCreateUserToken,
  useDeleteUserToken,
  useDisconnect,
  useMe,
  useUpdateNotifications,
  useUserTokens,
} from '../api/hooks'
import { errorMessage } from '../api/client'
import { type MailHold, useSendMailAgain } from '../api/mailHold'
import type { Notifications, Token } from '../api/types'
import { LinkForgeButton } from '../components/LinkForgeButton'
import { QueryState } from '../components/QueryState'
import { Ago, Button, CodeBlock, CopyButton, Help, Pill } from '../components/ui'
import { timeAgo } from '../lib/format'
import { mcpUrl } from '../lib/hosts'


function mcpSnippet(token?: string) {
  if (!token) return `claude mcp add --transport http visualci ${mcpUrl()}`
  return `claude mcp add --transport http visualci ${mcpUrl()} \\
  --header "Authorization: Bearer ${token}"`
}

/** The signed-in user's account: personal access tokens for coding agents (the MCP server) and scripts. */
export function AccountPage() {
  const me = useMe().data
  const q = useUserTokens()
  const create = useCreateUserToken()
  const [name, setName] = useState('')
  const [created, setCreated] = useState<string | null>(null)

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>Account</h1>
          {me && (
            <p className="muted">
              Signed in as {me.user.login ? `@${me.user.login}` : me.user.email}
            </p>
          )}
        </div>
      </div>

      <div className="tokens">
        <section>
          <div className="section-head">
            <h2>Connect a coding agent</h2>
          </div>
          <p className="muted">
            <span className="mono">{mcpUrl()}</span>{' '}
            <Help>Add this URL to any MCP client. It opens VisualCI’s sign-in. Tokens are for CI and scripts.</Help>
          </p>
          <CodeBlock code={mcpSnippet(created ?? undefined)} />
        </section>

        {me && (
          <section id="sign-ins">
            <div className="section-head">
              <h2>
                Sign-in accounts{' '}
                <Help>
                  Your access follows your permission on each organization's repositories. Used VisualCI with another
                  sign-in? Sign out, sign in that way, then link this one here.
                </Help>
              </h2>
              {me.forges.length > 0 && (
                <div className="section-actions">
                  {me.forges.map((f) => (
                    <LinkForgeButton key={f} forge={f} returnTo="/account">
                      Link {me.user.identities.some((i) => i.forge === f) ? 'another' : 'a'} {forgeLabel(f)} account
                    </LinkForgeButton>
                  ))}
                </div>
              )}
            </div>
            {me.user.identities.length === 0 ? (
              <p className="muted">None linked. You signed in with {me.user.email}.</p>
            ) : (
              <div className="table-wrap">
                <table className="tbl">
                  <tbody>
                    {me.user.identities.map((i) => (
                      <tr key={`${i.forge}:${i.login}`}>
                        <td className="mono">@{i.login}</td>
                        <td className="muted">{forgeLabel(i.forge)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </section>
        )}

        <section>
          <div className="section-head">
            <h2>Connected apps</h2>
          </div>
          <ConnectedApps />
        </section>

        <section className="panel">
          <h2>
            Create a personal access token{' '}
            <Help>Lets an agent or script do what you can here, in every organization, except billing.</Help>
          </h2>
          <form
            className="input-row"
            onSubmit={(e) => {
              e.preventDefault()
              create.mutate(name.trim() || 'Coding agent', {
                onSuccess: ({ token }) => {
                  setCreated(token)
                  setName('')
                },
              })
            }}
          >
            <label htmlFor="user-token-name" className="sr-only">
              Token name
            </label>
            <input
              id="user-token-name"
              className="input"
              placeholder="Claude Code on my laptop"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
            <Button type="submit" variant="primary" loading={create.isPending}>
              Create token
            </Button>
          </form>
          {create.isError && <p className="field-error">{errorMessage(create.error)}</p>}
          {created && (
            <div className="token-once" role="status">
              <div className="token-once-head">
                <strong>Copy this token now.</strong>
                <span className="muted">It won’t be shown again.</span>
              </div>
              <div className="token-value">
                <code className="mono">{created}</code>
                <CopyButton text={created} />
              </div>
            </div>
          )}
        </section>

        <section>
          <div className="section-head">
            <h2>Personal tokens</h2>
          </div>
          {!q.data ? (
            <QueryState error={q.error} isPending={q.isPending} />
          ) : (
            <TokenTable tokens={q.data.tokens} />
          )}
        </section>

        {me && <NotificationSettings notifications={me.notifications} hold={me.mail_hold ?? null} />}
      </div>
    </div>
  )
}

function TokenTable({ tokens }: { tokens: Token[] }) {
  const remove = useDeleteUserToken()
  const [confirming, setConfirming] = useState<number | null>(null)
  return tokens.length === 0 ? (
    <p className="muted">No tokens yet.</p>
  ) : (
    <div className="table-wrap">
      <table className="tbl">
        <thead>
          <tr>
            <th>Name</th>
            <th>Token</th>
            <th className="hide-sm">Last used</th>
            <th className="hide-sm">Created</th>
            <th className="num">
              <span className="sr-only">Actions</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {tokens.map((t) => (
            <tr key={t.id}>
              <td>{t.name}</td>
              <td className="mono muted">{t.prefix}…</td>
              <td className="hide-sm muted">{timeAgo(t.last_used_at)}</td>
              <td className="hide-sm muted">
                <Ago at={t.created_at} />
              </td>
              <td className="num">
                {confirming === t.id ? (
                  <span className="confirm">
                    <Button
                      size="sm"
                      variant="danger"
                      loading={remove.isPending}
                      onClick={() => remove.mutate(t.id, { onSuccess: () => setConfirming(null) })}
                    >
                      Delete token
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => setConfirming(null)}>
                      Keep
                    </Button>
                  </span>
                ) : (
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-label={`Delete ${t.name}`}
                    onClick={() => setConfirming(t.id)}
                  >
                    <TrashIcon size={14} /> Delete
                  </Button>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}

function ConnectedApps() {
  const q = useConnections()
  const disconnect = useDisconnect()
  const [confirming, setConfirming] = useState<string | null>(null)
  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const apps: Connection[] = q.data.connections
  if (apps.length === 0) return <p className="muted">No apps connected.</p>
  return (
    <div className="table-wrap">
      <table className="tbl">
        <thead>
          <tr>
            <th>App</th>
            <th className="hide-sm">Last used</th>
            <th className="hide-sm">Connected</th>
            <th className="num">
              <span className="sr-only">Actions</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {apps.map((a) => (
            <tr key={a.client_id}>
              <td>
                {a.name} {a.verified && <Pill tone="added">Verified</Pill>}
              </td>
              <td className="hide-sm muted">{timeAgo(a.last_used_at)}</td>
              <td className="hide-sm muted">
                <Ago at={a.connected_at} />
              </td>
              <td className="num">
                {confirming === a.client_id ? (
                  <span className="confirm">
                    <Button
                      size="sm"
                      variant="danger"
                      loading={disconnect.isPending}
                      onClick={() => disconnect.mutate(a.client_id, { onSuccess: () => setConfirming(null) })}
                    >
                      Disconnect
                    </Button>
                    <Button size="sm" variant="ghost" onClick={() => setConfirming(null)}>
                      Keep
                    </Button>
                  </span>
                ) : (
                  <Button size="sm" variant="ghost" onClick={() => setConfirming(a.client_id)}>
                    Disconnect
                  </Button>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}

/** The emails a person can turn off. Security emails, billing problems and running out of credits always go. */
function NotificationSettings({ notifications, hold }: { notifications: Notifications; hold: MailHold | null }) {
  const update = useUpdateNotifications()
  const items: { key: keyof Notifications; label: string }[] = [
    { key: 'low_credits', label: 'Low credits (80% and 95% used)' },
    { key: 'receipts', label: 'Credit packs bought automatically, and plan changes' },
    { key: 'review_waiting', label: 'Builds that have waited 15 minutes for your review' },
  ]
  return (
    <section>
      <div className="section-head">
        <h2>
          Notifications{' '}
          <Help label="About notification emails">
            For organizations you administer, and reviews in projects where you can approve. Security emails, failed
            payments and running out of credits always go.
          </Help>
        </h2>
      </div>
      {hold && <MailHoldNotice hold={hold} />}
      <div className="check-list">
      {items.map((i) => (
        <label className="check" key={i.key}>
          <input
            type="checkbox"
            checked={notifications[i.key]}
            disabled={update.isPending}
            onChange={(e) => update.mutate({ [i.key]: e.target.checked })}
          />
          <span>
            <strong>{i.label}</strong>
          </span>
        </label>
      ))}
      </div>
      {update.isError && <p className="field-error">{errorMessage(update.error)}</p>}
    </section>
  )
}

/** Mail to the person's address bounced or was paused: what happened, and "Send again". */
function MailHoldNotice({ hold }: { hold: MailHold }) {
  const again = useSendMailAgain()
  const until = hold.until ? new Date(hold.until).toLocaleDateString(undefined, { day: 'numeric', month: 'long' }) : 'next week'
  const what =
    hold.state === 'paused'
      ? `Emails to ${hold.address} were delayed three times in a row, so optional emails are paused until ${until}. Security emails still go.`
      : hold.state === 'complained'
        ? `${hold.address} marked a VisualCI email as spam, so only security emails go to it.`
        : `Emails to ${hold.address} bounced, so only security emails go to it.`
  return (
    <div className="notice project-notice" data-tone="changed" role="status">
      <span>
        {what}
        {hold.reason && <span className="muted"> The receiving server said: {hold.reason}</span>}
      </span>
      <Button size="sm" disabled={again.isPending} onClick={() => again.mutate()}>
        Send again
      </Button>
      {again.isError && <p className="field-error">{errorMessage(again.error)}</p>}
    </div>
  )
}
