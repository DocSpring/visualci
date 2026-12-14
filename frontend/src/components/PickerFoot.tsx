import { useEffect, useState } from 'react'
import type { RepositoryPicker } from '../api/types'
import { Help } from './ui'

type Installation = RepositoryPicker['installations'][number]

/**
 * The repository picker's foot: how to get a repository that isn't listed. For an installation that covers only the
 * repositories picked on GitHub, when it's the one being added to, one line says so (a repository made since isn't
 * there until it's chosen on GitHub, behind GitHub's password prompt); otherwise refresh, choose on GitHub, or install
 * on another account. After a refresh that listed nothing new, it says so.
 */
export function PickerFoot({
  org,
  installations,
  inView,
  refresh,
  refreshOffered = false,
}: {
  org: string
  installations: Installation[]
  /** The installation being added to: the tab picked, or the only one. */
  inView: Installation | undefined
  refresh: string
  /** The page already offers a refresh (the empty list's card), so the foot leaves it out. */
  refreshOffered?: boolean
}) {
  const listed = installations.reduce((n, i) => n + i.listed, 0)
  const { unchanged, remember } = useRefreshed(`vci-refreshed:${org}:${inView?.installation_id ?? ''}`, listed)
  return (
    <>
      {unchanged && (
        <p className="muted picker-foot" role="status">
          No new repositories.
        </p>
      )}
      {inView?.selected ? (
        <p className="muted picker-foot">
          VisualCI sees only the repositories you chose on {inView.account_login}.{' '}
          <a href={inView.settings_url}>Add more on GitHub</a>, then{' '}
          <a href={refresh} onClick={remember}>
            refresh
          </a>
          .{' '}
          <Help label="Why isn't my repository listed?">
            It covers the repositories picked at install. Add newer ones on GitHub's page for the App, which asks for your
            password.
          </Help>
        </p>
      ) : (
        <p className="muted picker-foot">
          {!refreshOffered && (
            <>
              Missing one?{' '}
              <a href={refresh} onClick={remember}>
                Refresh the list from GitHub
              </a>
              .{' '}
            </>
          )}
          Not listed? <ChooseOnGithub installations={inView ? [inView] : installations} />
          <a href="/github/install/another">install it on another account</a>. GitHub may ask for your password.
        </p>
      )}
    </>
  )
}

/** Whether the last refresh from GitHub listed nothing new: the count before it is kept for the round trip through
 * GitHub's sign-in, and read once on the way back. */
function useRefreshed(key: string, listed: number) {
  const [before] = useState(() => {
    try {
      return sessionStorage.getItem(key)
    } catch {
      return null
    }
  })
  useEffect(() => {
    try {
      sessionStorage.removeItem(key)
    } catch {
      // No session storage (a private window): nothing was kept
    }
  }, [key])
  const remember = () => {
    try {
      sessionStorage.setItem(key, String(listed))
    } catch {
      // No session storage: the refresh still happens, without the "nothing new" line
    }
  }
  return { unchanged: before != null && Number(before) >= listed, remember }
}

/** The App's settings on GitHub, where its repositories are chosen: one link, or one per account. */
function ChooseOnGithub({ installations }: { installations: Installation[] }) {
  if (installations.length === 0) return null
  if (installations.length === 1)
    return (
      <>
        <a href={installations[0].settings_url}>Choose the App's repositories</a> or{' '}
      </>
    )
  return (
    <>
      Choose the App's repositories on{' '}
      {installations.map((i, n) => (
        <span key={i.installation_id}>
          {n > 0 && ', '}
          <a href={i.settings_url}>{i.account_login}</a>
        </span>
      ))}{' '}
      or{' '}
    </>
  )
}
