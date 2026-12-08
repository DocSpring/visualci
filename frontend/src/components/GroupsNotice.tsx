import { Link } from '@tanstack/react-router'
import type { BuildGroups } from '../api/types'
import { n } from '../lib/format'
import { Help } from './ui'

/** A large suite's groups: how many didn't change since the build they match, listed on demand. */
export function GroupsNotice({ org, project, groups }: { org: string; project: string; groups: BuildGroups }) {
  const same = groups.same_as_build
  const total = groups.unchanged_groups + groups.changed_groups.length
  const since = same ? (
    <Link to="/$org/$project/builds/$number" params={{ org, project, number: same }}>
      #{same}
    </Link>
  ) : (
    'the baseline'
  )
  return (
    <div className="notice groups-notice">
      <p>
        {groups.manifest_matched ? (
          <>Nothing changed since {since}.</>
        ) : (
          <>
            {n(groups.unchanged_groups)} of {n(total)} groups unchanged since {since}.
          </>
        )}{' '}
        <Help label="How large runs are compared">
          A run of 500 or more snapshots is compared group by group first. A group that matches its baseline isn&rsquo;t
          sent again, and costs 1 credit.
        </Help>
      </p>
      {!groups.manifest_matched && (
        <details>
          <summary>Unchanged groups</summary>
          <ul className="groups-list mono">
            {groups.unchanged_group_keys.map((k) => (
              <li key={k}>{k || '(top level)'}</li>
            ))}
          </ul>
        </details>
      )}
    </div>
  )
}
