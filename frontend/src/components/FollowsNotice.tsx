import { Link } from '@tanstack/react-router'
import type { BuildDetail } from '../api/types'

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
  const who = `${build.pr_number != null ? 'Pull request build' : 'Build'} #${build.number}`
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
            {who} sent no snapshots, and {link} before it isn&rsquo;t approved yet{result}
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
