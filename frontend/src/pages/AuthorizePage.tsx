import { useId, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { CheckIcon, GithubLogoIcon, GitlabLogoIcon, WarningIcon } from '@phosphor-icons/react'
import { forgeLabel, isForge } from '../lib/forges'
import { get, post, errorMessage } from '../api/client'
import { Avatar, Button, ErrorBox, Help, Pill, Spinner } from '../components/ui'
import { Logo } from '../components/Logo'
import { siteUrl } from '../lib/hosts'

/** `/oauth/authorize`: an MCP client (Claude, Cursor, Codex) asks to act for someone. The server checks the request and
 * this page shows one of three steps: sign in (or sign up), approve, or why it can't connect. The form posts back to
 * `/oauth/authorize`, which oauth-provider answers with a redirect to the client. */

type App = {
  name: string
  verdict: 'verified' | 'unreviewed' | 'lookalike'
  source: string | null
  lookalike_of: string | null
  about: string
  warning: string | null
}

type Step =
  | { status: 'error'; message: string }
  | { status: 'sign_in'; app: App; return_to: string; forges: string[]; dev_login: boolean }
  | {
      status: 'consent'
      app: App
      scopes: string[]
      account: { name: string; email: string; login: string | null; avatar_url: string | null }
      just_signed_up: boolean
      hidden: [string, string][]
      csrf: string
    }

/** What each scope lets the app do, as a short item. */
const scopeLabels: Record<string, string> = {
  mcp: 'Your organizations and projects',
  admin: 'Admin access to all organizations',
}

function Verdict({ app }: { app: App }) {
  const pill =
    app.verdict === 'verified' ? (
      <Pill tone="added">
        <CheckIcon size={12} weight="bold" aria-hidden /> Verified
      </Pill>
    ) : app.verdict === 'lookalike' ? (
      <Pill tone="removed">Lookalike</Pill>
    ) : (
      <Pill>Unreviewed</Pill>
    )
  return (
    <span className="authz-verdict">
      {pill}
      <Help label="About this app">{app.about}</Help>
    </span>
  )
}

function Heading({ app }: { app: App }) {
  return (
    <div className="authz-head">
      <h1>Connect {app.name}</h1>
      <Verdict app={app} />
    </div>
  )
}

function SignInStep({ step }: { step: Extract<Step, { status: 'sign_in' }> }) {
  return (
    <>
      <Heading app={step.app} />
      {step.app.verdict === 'lookalike' && <Warning of={step.app.lookalike_of} />}
      <div className="signin">
        {step.forges.filter(isForge).map((f) => {
          const Icon = f === 'gitlab' ? GitlabLogoIcon : GithubLogoIcon
          return (
            <a key={f} className="btn btn-primary btn-lg" href={`/auth/${f}?return_to=${encodeURIComponent(step.return_to)}`}>
              <Icon size={18} weight="fill" aria-hidden />
              Continue with {forgeLabel(f)}
            </a>
          )
        })}
        {step.dev_login && <DevLogin returnTo={step.return_to} primary={step.forges.length === 0} />}
      </div>
    </>
  )
}

/** Development servers only: sign in (or sign up) by email, then come back to the request. */
function DevLogin({ returnTo, primary }: { returnTo: string; primary: boolean }) {
  const [email, setEmail] = useState('owner@visualci.test')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const id = useId()
  return (
    <form
      className="devlogin"
      onSubmit={async (e) => {
        e.preventDefault()
        setBusy(true)
        setError(null)
        try {
          await post('/auth/dev-login', { email: email.trim(), return_to: returnTo })
          window.location.assign(returnTo)
        } catch (err) {
          setError(errorMessage(err))
          setBusy(false)
        }
      }}
    >
      <label htmlFor={id}>Development sign-in</label>
      <div className="input-row">
        <input
          id={id}
          className="input"
          type="email"
          required
          autoComplete="email"
          value={email}
          onChange={(e) => setEmail(e.target.value)}
        />
        <Button type="submit" variant={primary ? 'primary' : 'secondary'} loading={busy}>
          Continue
        </Button>
      </div>
      {error && <div className="field-error">{error}</div>}
    </form>
  )
}

/** The one warning that can't hide in a tooltip: an app named like one it isn't. */
function Warning({ of }: { of: string | null }) {
  if (!of) return null
  return (
    <p className="notice authz-warning" data-tone="removed" role="alert">
      <WarningIcon size={16} weight="bold" aria-hidden />
      <span>This isn’t {of}. Cancel unless you know this app.</span>
    </p>
  )
}

function ConsentStep({ step }: { step: Extract<Step, { status: 'consent' }> }) {
  const { account } = step
  return (
    <>
      <Heading app={step.app} />
      {step.app.verdict === 'lookalike' && <Warning of={step.app.lookalike_of} />}
      <dl className="authz-facts">
        <div>
          <dt>Account</dt>
          <dd className="authz-account">
            <Avatar name={account.name} url={account.avatar_url} size={22} />
            <span>{account.login ?? account.email}</span>
            {step.just_signed_up && <Pill tone="info">New</Pill>}
          </dd>
        </div>
        <div>
          <dt>Access</dt>
          <dd>
            <ul className="authz-scopes">
              {step.scopes.map((s) => (
                <li key={s}>{scopeLabels[s] ?? s}</li>
              ))}
            </ul>
          </dd>
        </div>
      </dl>
      {/* A plain form post: the server answers with a redirect to the app (or its own error page). */}
      <form method="post" action="/oauth/authorize" className="authz-actions">
        {step.hidden.map(([k, v]) => (
          <input key={k} type="hidden" name={k} value={v} />
        ))}
        <input type="hidden" name="csrf" value={step.csrf} />
        <Button type="submit" name="decision" value="approve" variant="primary">
          Approve
        </Button>
        <Button type="submit" name="decision" value="deny">
          Cancel
        </Button>
      </form>
    </>
  )
}

export function AuthorizePage() {
  const search = typeof window === 'undefined' ? '' : window.location.search
  const step = useQuery({
    queryKey: ['oauth-authorize', search],
    queryFn: () => get<Step>(`/api/ui/oauth/authorize${search}`),
    staleTime: Infinity,
    retry: false,
  })
  return (
    <main className="gate authz">
      <Logo />
      {step.isPending && <Spinner />}
      {step.isError && <ErrorBox error={step.error} title="Couldn’t reach the server" />}
      {step.data?.status === 'error' && (
        <>
          <h1>Can’t connect</h1>
          <p className="muted">{step.data.message}</p>
          <a className="btn" href={siteUrl('/docs/agents/')}>
            Docs
          </a>
        </>
      )}
      {step.data?.status === 'sign_in' && <SignInStep step={step.data} />}
      {step.data?.status === 'consent' && <ConsentStep step={step.data} />}
    </main>
  )
}
