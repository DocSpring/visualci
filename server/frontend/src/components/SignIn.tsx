import { useId, useState } from 'react'
import { GithubLogoIcon } from '@phosphor-icons/react'
import { useDevLogin, useProviders } from '../api/hooks'
import { errorMessage } from '../api/client'
import { Button, Skeleton } from './ui'
import { appUrl } from '../lib/hosts'

/** Sign-in with GitHub, on the app. A production build fetches nothing: the landing page and docs are a static site,
 * and GitHub is the only sign-in. The development build asks the server, which can also offer an email-only dev login. */
export function SignIn({ compact }: { compact?: boolean }) {
  if (import.meta.env.PROD) {
    return (
      <div className={compact ? 'signin signin-compact' : 'signin'}>
        <GithubButton />
      </div>
    )
  }
  return <DevSignIn compact={compact} />
}

function GithubButton() {
  return (
    <a className="btn btn-primary btn-lg" href={appUrl('/auth/github')}>
      <GithubLogoIcon size={18} weight="fill" aria-hidden />
      Sign in with GitHub
    </a>
  )
}

function DevSignIn({ compact }: { compact?: boolean }) {
  const providers = useProviders()
  const devLogin = useDevLogin()
  const [email, setEmail] = useState('owner@visualci.test')
  const emailId = useId()

  if (providers.isPending) return <Skeleton lines={2} height={36} />
  if (providers.isError) return <p className="field-error">Couldn't reach the server to sign in. Is it running?</p>

  const { github, dev_login } = providers.data
  return (
    <div className={compact ? 'signin signin-compact' : 'signin'}>
      {github && <GithubButton />}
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
