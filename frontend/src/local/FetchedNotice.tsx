import { Help } from '../components/Tooltip'
import type { LocalInfo } from './info'

/** `visualci review` of a run fetched from CI, as labels and values: the run (linked), its commit, and this checkout's
 * when it isn't the run's. A run that may be a fork's pull request's is amber, and says to check every change. */
export function FetchedNotice({ fetched, column }: { fetched: NonNullable<LocalInfo['fetched']>; column: boolean }) {
  const short = (commit: string) => commit.slice(0, 7)
  // The run's number, when its link ends in one; linked only over http(s)
  const number = /\/(\d+)\/?$/.exec(fetched.run)?.[1]
  const name = number ? `CI run ${number}` : 'CI run'
  const run = /^https?:\/\//.test(fetched.run) ? (
    <a href={fetched.run} target="_blank" rel="noreferrer">
      {name}
    </a>
  ) : (
    name
  )
  const compared = "Its new files, compared here with this checkout's references."
  const values = (
    <>
      {/* Each label stays with its value: a narrow screen breaks the line only between them */}
      <span className="nowrap">{run}</span> ·{' '}
      <span className="nowrap">
        commit <code>{short(fetched.commit)}</code>
      </span>
      {fetched.head && (
        <>
          {' '}
          ·{' '}
          <span className="nowrap">
            this checkout <code>{short(fetched.head)}</code>
          </span>
        </>
      )}
    </>
  )
  const className = `notice report-notice${column ? ' report-notice-column' : ''}`
  if (!fetched.fork) {
    return (
      <div className={className} data-tone={fetched.head ? 'changed' : undefined}>
        <p>
          {values} <Help label="About this run">{compared}</Help>
        </p>
      </div>
    )
  }
  return (
    <div className={className} data-tone="changed">
      <p>
        <strong>May be from a fork's pull request</strong>{' '}
        <Help label="About this run">Anyone could have made its files. {compared}</Help>
        <br />
        Check every change before approving.
        <br />
        {values}
      </p>
    </div>
  )
}
