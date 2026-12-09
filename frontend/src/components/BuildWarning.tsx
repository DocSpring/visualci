import { Fragment } from 'react'
import { Link } from '@tanstack/react-router'
import { Help } from './ui'

/** What leaves a branch's earlier build out of a commit's history: the (?) beside that warning. */
export const HISTORY_NOTE =
  "A rebase or a force-push rewrote the branch, or a shallow clone sent too little of its history. What that build changed may be the old branch's, so it isn't compared here."

/** A build's warning, as the server words it for every place it shows (the build page, get_build, the GitHub check):
 * each "Build #N" in it links to that build, and the one for a build left out of the commit's history
 * (`reruns::Held::LeftOut`) gets a (?) saying what leaves one out. */
export function BuildWarning({ org, project, text }: { org: string; project: string; text: string }) {
  const parts = text.split(/(Build #\d+)/)
  return (
    <p className="notice">
      {parts.map((part, i) => {
        const number = /^Build #(\d+)$/.exec(part)?.[1]
        if (!number) return <Fragment key={i}>{part}</Fragment>
        return (
          <Link key={i} to="/$org/$project/builds/$number" params={{ org, project, number: Number(number) }}>
            {part}
          </Link>
        )
      })}
      {text.includes("isn't in this commit's history") && <Help label="Why isn't it in the history?">{HISTORY_NOTE}</Help>}
    </p>
  )
}
