import { useState } from 'react'
import { TrashIcon } from '@phosphor-icons/react'
import { useCreateUserToken, useDeleteUserToken, useMe, useUserTokens } from '../api/hooks'
import { errorMessage } from '../api/client'
import type { Token } from '../api/types'
import { QueryState } from '../components/QueryState'
import { Button, CodeBlock, CopyButton } from '../components/ui'
import { fullDate, timeAgo } from '../lib/format'
import { mcpUrl } from '../lib/hosts'

function mcpSnippet(token?: string) {
  const t = token ?? 'vcu_...'
  return `claude mcp add --transport http visualci ${mcpUrl()} \\
  --header "Authorization: Bearer ${t}"`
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
              Signed in as {me.user.github_login ? `@${me.user.github_login}` : me.user.email}
            </p>
          )}
        </div>
      </div>

      <div className="tokens">
        <section className="panel">
          <h2>Create a personal access token</h2>
          <p className="muted">
            A personal token lets a coding agent or a script do anything you can do here, in every organization you
            belong to: look at builds and diffs, approve or reject changes, run comparisons, and manage projects,
            settings and project tokens. Choosing a plan and paying stay with you.
          </p>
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
            <h2>Connect a coding agent</h2>
          </div>
          <p className="muted">
            VisualCI’s MCP server is at <span className="mono">{mcpUrl()}</span>. For Claude Code:
          </p>
          <CodeBlock code={mcpSnippet(created ?? undefined)} />
          <p className="muted">
            Other agents take the same URL with the header <span className="mono">Authorization: Bearer vcu_…</span>
          </p>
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
              <td className="hide-sm muted" title={fullDate(t.created_at)}>
                {timeAgo(t.created_at)}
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
