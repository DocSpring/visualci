import { ApiError, errorMessage } from '../api/client'
import { useRetryGithubSync } from '../api/hooks'
import type { GithubSync } from '../api/types'
import { Button, Spinner } from './ui'

/**
 * The listing after the person's last GitHub sign-in (their installations and repositories): loading, or failed with
 * a way to try again (or to sign in again when the token from their sign-in has expired). Nothing once it's in.
 */
export function GithubSyncNotice({ sync, signIn, what }: { sync: GithubSync; signIn: string; what: 'repositories' | 'installations' }) {
  const retry = useRetryGithubSync()
  if (sync === 'done') return null
  if (sync === 'syncing') {
    return (
      <div className="notice github-sync" aria-live="polite">
        <Spinner small />
        <span>Loading your {what} from GitHub…</span>
      </div>
    )
  }
  const expired = sync === 'sign_in_again' || (retry.error instanceof ApiError && retry.error.code === 'sign_in_again')
  const failedAgain = retry.error && !expired ? errorMessage(retry.error) : null
  return (
    <div className="notice github-sync" data-tone="removed" role="alert">
      <span>
        {expired ? `Sign in with GitHub again to load your ${what}.` : `Couldn’t load your ${what} from GitHub.`}
        {failedAgain && <span className="github-sync-error"> {failedAgain}</span>}
      </span>
      {expired ? (
        <a className="btn btn-secondary btn-sm" href={signIn}>
          Sign in with GitHub again
        </a>
      ) : (
        <Button size="sm" loading={retry.isPending} onClick={() => retry.mutate()}>
          Try again
        </Button>
      )}
    </div>
  )
}
