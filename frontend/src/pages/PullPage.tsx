import { Link, getRouteApi } from '@tanstack/react-router'
import { useChangeRequestWords, usePrChangeset } from '../api/hooks'
import type { ChangesetEntry, ChangesetSuite } from '../api/changeset-types'
import { QueryState } from '../components/QueryState'
import { Empty, Help, Pill, type Tone } from '../components/ui'

const route = getRouteApi('/_app/$org/$project/pulls/$number')

const changeTone: Record<ChangesetEntry['change'], Tone> = { added: 'added', changed: 'changed', removed: 'removed' }
const reviewTone: Record<ChangesetEntry['review'], Tone> = {
  approved: 'neutral',
  pending: 'info',
  rejected: 'removed',
  failed: 'removed',
}

/** "This PR vs base": everything a pull request changes, across all of its builds, against its fork point. */
export function PullPage() {
  const { org, project, number } = route.useParams()
  const q = usePrChangeset(org, project, number)
  const words = useChangeRequestWords(org, project)
  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const suites = q.data.suites
  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>
            {words.One} #{number}{' '}
            <Help label="About this view">
              Every snapshot this {words.one} adds, changes or removes, across its builds, against the baseline it
              forked from, including changes already approved.
            </Help>
          </h1>
          <p className="muted">
            <Link to="/$org/$project" params={{ org, project }} className="mono">
              {org}/{project}
            </Link>
          </p>
        </div>
      </div>
      {suites.map((s) => (
        <SuiteChanges key={s.name} org={org} project={project} suite={s} showName={suites.length > 1} short={words.short} />
      ))}
    </div>
  )
}

function SuiteChanges({
  org,
  project,
  suite,
  showName,
  short,
}: {
  org: string
  project: string
  suite: ChangesetSuite
  showName: boolean
  /** PR or MR. */
  short: string
}) {
  const { added, changed, removed } = suite.counts
  // Counts only beside the list: when no build has finished comparing, or nothing changed, the box below says so
  const counted = suite.finished && suite.entries.length > 0
  const base = suite.base_build != null ? `build #${suite.base_build} on the base branch` : null
  const counts = `${changed} changed, ${added} added, ${removed} removed`
  return (
    <section>
      <div className="section-head">
        <h2>{showName ? suite.name : `This ${short} vs base`}</h2>
      </div>
      <p className="hint pull-summary">
        {counted ? `${counts}${base ? ` since ${base}` : ''}, across` : base ? `Since ${base}, across` : 'Across'}{' '}
        {suite.builds} {suite.builds === 1 ? 'build' : 'builds'} (
        <Link to="/$org/$project/builds/$number" params={{ org, project, number: suite.first_build }}>
          #{suite.first_build}
        </Link>
        {suite.head_build !== suite.first_build && (
          <>
            {' '}
            to{' '}
            <Link to="/$org/$project/builds/$number" params={{ org, project, number: suite.head_build }}>
              #{suite.head_build}
            </Link>
          </>
        )}
        ){suite.pending > 0 && <>. {suite.pending} not approved yet.</>}
      </p>
      {!suite.finished ? (
        <Empty title="No build of this suite has finished comparing yet" />
      ) : suite.entries.length === 0 ? (
        <Empty title="No changes against the base" />
      ) : (
        <div className="table-wrap">
          <table className="tbl">
            <thead>
              <tr>
                <th>Snapshot</th>
                <th>Change</th>
                <th>Review</th>
              </tr>
            </thead>
            <tbody>
              {suite.entries.map((e) => (
                <tr key={`${e.name}@${e.platform}`}>
                  <td>
                    <span className="mono public-url">{e.name}</span>
                    {e.platform && <span className="muted"> {e.platform}</span>}
                  </td>
                  <td>
                    <Pill tone={changeTone[e.change]}>{e.change}</Pill>
                  </td>
                  <td>
                    <Pill tone={reviewTone[e.review]}>{e.review}</Pill>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  )
}
