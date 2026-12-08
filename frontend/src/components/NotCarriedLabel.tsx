import { Link } from '@tanstack/react-router'
import type { SnapshotRow } from '../api/types'

type Hint = NonNullable<SnapshotRow['not_carried']>

/** Why a merge queue build's change waits although its pull request approved it, in the words `get_build` and the
 * check use ("PR #41's approval didn't carry over: main changed this after build #4"), with "build #4" its one link. */
export function NotCarriedLabel({ org, project, hint }: { org: string; project: string; hint: Hint }) {
  const ref = `build #${hint.build}`
  const at = hint.label.indexOf(ref)
  if (at < 0) return <span>{hint.label}.</span>
  return (
    <span>
      {hint.label.slice(0, at)}
      <Link to="/$org/$project/builds/$number" params={{ org, project, number: hint.build }}>
        {ref}
      </Link>
      {hint.label.slice(at + ref.length)}.
    </span>
  )
}
