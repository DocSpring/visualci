import { useId, useState } from 'react'
import { GithubLogoIcon } from '@phosphor-icons/react'
import { useDevLogin, useProviders } from '../api/hooks'
import { errorMessage } from '../api/client'
import { Button, Skeleton } from './ui'
import { appUrl } from '../lib/hosts'
import { openAppHref, useAppSession, type AppSession } from '../lib/appSession'

/** "Open app" in place of a Sign in button, for a browser signed in to app.visualci.com. */
export function OpenAppButton({ session, large }: { session: AppSession; large?: boolean }) {
  return (
    <a className={`btn btn-primary site-auth${large ? ' btn-lg' : ''}`} href={openAppHref(session)}>
      {session.avatar_url && <img className="site-auth-avatar" src={session.avatar_url} alt="" width={16} height={16} />}
      Open app
    </a>
  )
}

/** Sign-in with GitHub, on the app. A production build fetches nothing: the landing page and docs are a static site,
 * and GitHub is the only sign-in. The development build asks the server, which can also offer an email-only dev login. */
/** `returnTo`: where to land after a GitHub sign-in (a path on the app), such as the /device page with its code. */
export function SignIn({ compact, returnTo }: { compact?: boolean; returnTo?: string }) {
  // Signed in on the app already: the site's sign-in becomes "Open app".
  const session = useAppSession()
  if (session?.signed_in) {
    return (
      <div className={compact ? 'signin signin-compact' : 'signin'}>
        <OpenAppButton session={session} large />
      </div>
    )
  }
  if (import.meta.env.PROD) {
    return (
      <div className={compact ? 'signin signin-compact' : 'signin'}>
        <GithubButton returnTo={returnTo} />
      </div>
    )
  }
  return <DevSignIn compact={compact} returnTo={returnTo} />
}

function GithubButton({ returnTo }: { returnTo?: string }) {
  return (
    <a className="btn btn-primary btn-lg site-auth" href={appUrl(returnTo ? `/auth/github?return_to=${encodeURIComponent(returnTo)}` : '/auth/github')}>
      <GithubLogoIcon size={18} weight="fill" aria-hidden />
      Sign in with GitHub
    </a>
  )
}

function DevSignIn({ compact, returnTo }: { compact?: boolean; returnTo?: string }) {
  const providers = useProviders()
  const devLogin = useDevLogin()
  const [email, setEmail] = useState('owner@visualci.test')
  const emailId = useId()

  if (providers.isPending) return <Skeleton lines={2} height={36} />
  if (providers.isError) return <p className="field-error">Couldn't reach the server to sign in. Is it running?</p>

  const { github, dev_login } = providers.data
  return (
    <div className={compact ? 'signin signin-compact' : 'signin'}>
      {github && <GithubButton returnTo={returnTo} />}
      {dev_login && (
        <form
          className="devlogin"
          onSubmit={(e) => {
            e.preventDefault()
            devLogin.mutate(email.trim())
          }}
        >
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
            <Button type="submit" variant={github ? 'secondary' : 'primary'} loading={devLogin.isPending}>
              Sign in
            </Button>
          </div>
          {devLogin.isError && <div className="field-error">{errorMessage(devLogin.error)}</div>}
        </form>
      )}
      {!github && !dev_login && (
        <p className="muted">No sign-in method is configured on this server. Set up a GitHub app to sign in.</p>
      )}
    </div>
  )
}
