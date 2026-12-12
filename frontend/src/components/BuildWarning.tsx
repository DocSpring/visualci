import { Fragment } from 'react'
import { Link } from '@tanstack/react-router'
import { WarningIcon } from '@phosphor-icons/react'
import { Help } from './ui'

/** What leaves a branch's earlier build out of a commit's history: the (?) beside that warning. */
const HISTORY_NOTE =
  "A rebase, a force-push or a shallow clone left it out. Its changes may be the old branch's, so they aren't compared here."

/** The untitled-screenshots warning (visualci-core `untitled_warning`: "9 gallery screenshots have no title: …"), and
 * what its (?) says to do. */
const UNTITLED = /^\d+ gallery screenshots? ha(?:s|ve) no title: /
const UNTITLED_NOTE = 'Add a title in visualci.yml under gallery.entries, or set gallery.strict: true to fail the build.'

/** A build's warning, as the server words it for every place it shows (the build page, get_build, the GitHub check):
 * each "Build #N" in it links to that build, and the one for a build left out of the commit's history
 * (`reruns::Held::LeftOut`) gets a (?) saying what leaves one out, and the one listing untitled gallery screenshots a
 * (?) saying how to title them. Every warning is the amber notice, with a warning sign. */
export function BuildWarning({ org, project, text }: { org: string; project: string; text: string }) {
  const parts = text.split(/(Build #\d+)/)
  return (
    <p className="notice" data-tone="changed">
      <WarningIcon size={16} weight="fill" className="notice-warning-icon" aria-hidden />
      {/* One inline run of text: the notice is a flex row, and only the sign and the (?) sit beside it. */}
      <span>
        {parts.map((part, i) => {
          const number = /^Build #(\d+)$/.exec(part)?.[1]
          if (!number) return <Fragment key={i}>{part}</Fragment>
          return (
            <Link key={i} to="/$org/$project/builds/$number" params={{ org, project, number: Number(number) }}>
              {part}
            </Link>
          )
        })}
      </span>
      {text.includes("isn't in this commit's history") && <Help label="Why isn't it in the history?">{HISTORY_NOTE}</Help>}
      {UNTITLED.test(text) && <Help label="How do I title them?">{UNTITLED_NOTE}</Help>}
    </p>
  )
}

export { GroupsNotice } from './GroupsNotice'
export { ReviewNotes } from './ReviewNotes'

/** A build's warnings, one notice each. The build page loads this module apart from every page's script (js-budget),
 * starting as soon as its own module loads. */
export function BuildWarnings({ org, project, warnings }: { org: string; project: string; warnings?: string[] }) {
  return warnings?.map((w) => <BuildWarning key={w} org={org} project={project} text={w} />)
}
