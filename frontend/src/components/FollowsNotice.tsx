import { Link } from '@tanstack/react-router'
import { buildPath, keys } from '../api/hooks'
import { livePath, useLive } from '../api/live'
import { changeRequestWords } from '../lib/forges'
import type { BuildDetail } from '../api/types'

/**
 * The build a build page shows: the one this build follows, if any, whose snapshots, reviews and downloads are its,
 * and whose stream refreshes the page. `reviewed(then)` is a review's `onSuccess`: it runs `then` and reads the page again.
 */
export function useShownBuild(
  org: string,
  project: string,
  number: number,
  q: { data?: { build: BuildDetail }; refetch: () => unknown },
) {
  const shown = q.data?.build.follows?.build ?? number
  useLive(shown !== number ? livePath(buildPath(org, project, shown)) : null, [keys.build(org, project, number)])
  const reviewed = (then: () => void) => () => {
    then()
    if (shown !== number) void q.refetch()
  }
  return { shown, reviewed }
}

/** One line: which build this one shows the result of, and why, that build linked. */
export function FollowsNotice({
  org,
  project,
  build,
  follows,
}: {
  org: string
  project: string
  build: BuildDetail
  follows: NonNullable<BuildDetail['follows']>
}) {
  const who = `${build.pr_number != null ? `${changeRequestWords(build.forge?.label).One} build` : 'Build'} #${build.number}`
  const link = (
    <Link to="/$org/$project/builds/$number" params={{ org, project, number: follows.build }}>
      build #{follows.build}
    </Link>
  )
  const result = <>, so it shows that build&rsquo;s result.</>
  return (
    // One child: the notice is a flex row, which would space the link out from the words around it.
    <p className="notice">
      <span>
        {follows.kind === 'twin' ? (
          <>
            {who} sent the same snapshots as {link}
            {result}
          </>
        ) : follows.kind === 'covered' ? (
          <>
            {who} sent no snapshots, and {link} already covers this commit{result}
          </>
        ) : follows.kind === 'behind' ? (
          <>
            {who} sent no snapshots on purpose, so it shows the result of {link}.
          </>
        ) : (
          <>
            {who} shows the result of {link}.
          </>
        )}
      </span>
    </p>
  )
}
