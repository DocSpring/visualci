import { useId, useState } from 'react'
import { GithubLogoIcon, GitlabLogoIcon } from '@phosphor-icons/react'
import { CodebergIcon } from './CodebergIcon'
import { FORGE_LABELS, PRODUCTION_FORGES, isForge, type ForgeName } from '../lib/forges'
import { useDevLogin, useProviders } from '../api/hooks'
import { errorMessage } from '../api/client'
import { Button, Skeleton } from './ui'
import { appUrl } from '../lib/hosts'
import { openAppHref, useAppSession, type AppSession } from '../lib/appSession'

/** "Open app" in place of a Sign in button, for a browser signed in to app.visualci.com. Before the session is known
 * (`session` null) it's the hint's version: in the page beside Sign in, and shown by CSS when the hint cookie says so. */
export function OpenAppButton({ session, large }: { session: AppSession | null; large?: boolean }) {
  return (
    <a
      className={`btn btn-primary site-auth${large ? ' btn-lg' : ''}${session ? '' : ' site-auth-in'}`}
      href={session ? openAppHref(session) : appUrl('/')}
    >
      {session?.avatar_url && <img className="site-auth-avatar" src={session.avatar_url} alt="" width={16} height={16} />}
      Open app
    </a>
  )
}

/** Sign-in with a forge, on the app. A production build fetches nothing: the landing page and docs are a static site,
 * offering `PRODUCTION_FORGES`. The development build asks the server, which can also offer an email-only dev login.
 * `returnTo`: where to land after signing in (a path on the app), such as the /device page with its code. */
export function SignIn({ compact, returnTo }: { compact?: boolean; returnTo?: string }) {
  // Signed in on the app already: the site's sign-in becomes "Open app".
  const session = useAppSession()
  const box = compact ? 'signin signin-compact' : 'signin'
  if (session?.signed_in) {
    return (
      <div className={box}>
        <OpenAppButton session={session} large />
      </div>
    )
  }
  // Not known yet: both, and the hint's class picks one before the first paint.
  const hint = session ? null : (
    <div className={`${box} site-auth-in`}>
      <OpenAppButton session={null} large />
    </div>
  )
  if (import.meta.env.PROD) {
    return (
      <>
        {hint}
        <div className={`${box}${hint ? ' site-auth-out' : ''}`}>
          {PRODUCTION_FORGES.map((f) => (
            <ForgeButton key={f} forge={f} returnTo={returnTo} />
          ))}
        </div>
      </>
    )
  }
  return (
    <>
      {hint}
      <div className={hint ? 'site-auth-out' : undefined}>
        <DevSignIn compact={compact} returnTo={returnTo} />
      </div>
    </>
  )
}

function ForgeButton({ forge, returnTo }: { forge: ForgeName; returnTo?: string }) {
  const Icon = { github: GithubLogoIcon, gitlab: GitlabLogoIcon, forgejo: CodebergIcon }[forge]
  const path = `/auth/${forge}`
  return (
    <a className="btn btn-primary btn-lg site-auth" href={appUrl(returnTo ? `${path}?return_to=${encodeURIComponent(returnTo)}` : path)}>
      <Icon size={18} weight="fill" aria-hidden />
      Sign in with {FORGE_LABELS[forge]}
    </a>
  )
}

function DevSignIn({ compact, returnTo }: { compact?: boolean; returnTo?: string }) {
  const providers = useProviders()
  const devLogin = useDevLogin()
  const [email, setEmail] = useState('owner@visualci.test')
  const emailId = useId()

  if (providers.isPending) return <Skeleton lines={2} height={36} />
  // unshot: the development build's sign-in; the shots use the production build, which never asks for providers
  if (providers.isError) return <p className="field-error">Couldn't reach the server to sign in. Is it running?</p>

  const { forges, dev_login } = providers.data
  return (
    <div className={compact ? 'signin signin-compact' : 'signin'}>
      {forges.filter(isForge).map((f) => (
        <ForgeButton key={f} forge={f} returnTo={returnTo} />
      ))}
      {dev_login && (
        <form
          className="devlogin"
          onSubmit={(e) => {
            e.preventDefault()
            devLogin.mutate(email.trim())
          }}
        >
          {/* unshot: the development build's sign-in (above) */}
          <label htmlFor={emailId}>Development sign-in</label>
          <div className="input-row">
            <input
              id={emailId}
              className="input"
              type="email"
              required
              autoComplete="email"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
            />
            <Button type="submit" variant={forges.length ? 'secondary' : 'primary'} loading={devLogin.isPending}>
              Sign in
            </Button>
          </div>
          {devLogin.isError && <div className="field-error">{errorMessage(devLogin.error)}</div>}
        </form>
      )}
      {!forges.length && !dev_login && (
        // unshot: the development build's sign-in (above)
        <p className="muted">No sign-in method is configured on this server. Set up GitHub or GitLab sign-in.</p>
      )}
    </div>
  )
}
