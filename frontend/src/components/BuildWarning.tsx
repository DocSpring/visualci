import { Fragment } from 'react'
import { Link } from '@tanstack/react-router'
import { WarningIcon } from '@phosphor-icons/react'
import { Help } from './ui'

/** Each warning the server keeps to one line, by its words, with what its (?) explains: its label and its note. */
const NOTES: [RegExp, string, string][] = [
  [
    /isn't in this commit's history/,
    "Why isn't it in the history?",
    "A rebase, a force-push or a shallow clone left it out. Its changes may be the old branch's, so they aren't compared here.",
  ],
  [
    /^\d+ gallery screenshots? ha(?:s|ve) no title: /,
    'How do I title them?',
    'Add a title in visualci.yml under gallery.entries, or set gallery.strict: true to fail the build.',
  ],
  [
    /^Carries \d+ unapproved changes? from build #\d+\.$/,
    'What does it carry?',
    "This run didn't send these snapshots, and this branch's last build of the suite changed, added or removed them without an approval. They're compared with the baseline here, so review them in this build. A rejected change stays rejected.",
  ],
  [
    /^Waits for a review: build #\d+ hadn't finished after/,
    'Why does it wait?',
    "That build is this branch's last build of the suite. Until it finishes, VisualCI can't tell whether the snapshots this run didn't send changed there, so this build doesn't pass on the old baseline.",
  ],
  [
    /^Waits for a review: build #\d+ of .+ hadn't finished, so/,
    'Why does it wait?',
    "That build ran at the last commit of a pull request merged here. It hadn't finished a few minutes after this one, so this build compares an earlier build's snapshots and waits for a review.",
  ],
  [
    /^Finalized by build #\d+, a rerun that sent nothing\.$/,
    'What happened?',
    "This run's jobs sent their snapshots, but the job that finalizes never ran: perhaps a job before it failed. The rerun of the failed jobs finalized it.",
  ],
  [
    /^\d+ changes? from build #\d+ of .+, merged at this commit\.$/,
    'Where are they from?',
    "This run didn't send these snapshots. The pull request's jobs ran on its branch, and its changes are compared with this branch's baseline here.",
  ],
  [
    /^The gallery is off, so/,
    'How do I publish them?',
    "Turn the gallery on in the project's settings (gallery_enabled).",
  ],
  [
    /^visualci\.yml no longer validates: /,
    'What does this mean?',
    "This build was compared before the file stopped validating, and is now shown with the project's settings. Send the build again to compare it with a valid file.",
  ],
  [
    /^The ignore rule for .+ matched no snapshot\.$/,
    'Why not?',
    "It matched nothing in this build or any other suite of the project. Globs match snapshot names as VisualCI shows them, without the root of the uploaded path.",
  ],
  [/ci_mode: .+ is looser than the project's/, 'Why?', 'visualci.yml can only make the mode stricter.'],
]

/** A build's warning, as the server words it for every place it shows (the build page, get_build, the GitHub check):
 * each "Build #N" in it links to that build, and the one for a build left out of the commit's history
 * (`reruns::Held::LeftOut`) and each one the server keeps to one line get a (?) that explains it (NOTES). Every warning
 * is the amber notice, with a warning sign. */
export function BuildWarning({ org, project, text }: { org: string; project: string; text: string }) {
  const parts = text.split(/([Bb]uild #\d+)/)
  const note = NOTES.find(([words]) => words.test(text))
  return (
    <p className="notice" data-tone="changed">
      <WarningIcon size={16} weight="fill" className="notice-warning-icon" aria-hidden />
      {/* One inline run of text: the notice is a flex row, and only the sign and the (?) sit beside it. */}
      <span>
        {parts.map((part, i) => {
          const number = /^[Bb]uild #(\d+)$/.exec(part)?.[1]
          if (!number) return <Fragment key={i}>{part}</Fragment>
          return (
            <Link key={i} to="/$org/$project/builds/$number" params={{ org, project, number: Number(number) }}>
              {part}
            </Link>
          )
        })}
      </span>
      {note && <Help label={note[1]}>{note[2]}</Help>}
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
