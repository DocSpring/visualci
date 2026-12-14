import { Link, getRouteApi } from '@tanstack/react-router'
import { useState } from 'react'
import { GithubLogoIcon } from '@phosphor-icons/react'
import { type CigenOwner, useCigenOwners } from '../api/cigen'
import { type PendingPurge, CigenPurgeDialog } from '../components/CigenPurgeDialog'
import { CigenRepository } from '../components/CigenRepository'
import { QueryState } from '../components/QueryState'
import { Ago, Button, CodeBlock, Empty, Pill } from '../components/ui'
import { apiUrl, siteUrl } from '../lib/hosts'
import '../components/cigen.css'

/** The page's place: a repository opened, its passes narrowed to one job, and a key asked about. */
export type CigenSearch = { repository?: string; job?: string; why?: string }

const route = getRouteApi('/_app/account/cigen')

const count = (n: number) => n.toLocaleString('en-US')

/** cigen's pass store (sc-9205): the passes cigen recorded for each GitHub owner this person sees. */
export function CigenPage() {
  const q = useCigenOwners()
  const search = route.useSearch()
  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const owners = q.data.owners
  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>cigen passes</h1>
          <p className="muted">
            Jobs cigen skips because the same inputs already passed.{' '}
            <a href={siteUrl('/docs/reference/cigen/')}>How the pass store works</a>
          </p>
        </div>
      </div>
      {owners.length === 0 ? (
        <NoPasses />
      ) : (
        <div className="cigen-owners">
          {owners.map((o) => (
            <Owner key={o.id} owner={o} search={search} />
          ))}
        </div>
      )}
    </div>
  )
}

/** Nobody this person sees holds passes yet: how to start, and how to reach an organization's. */
function NoPasses() {
  return (
    <Empty title="No passes yet" wide>
      <p>
        Point cigen&rsquo;s pass store at VisualCI in <code>cigen.yml</code>. Passes from your own repositories show up
        here after the next run.
      </p>
      <CodeBlock code={`pass_store:\n  url: ${apiUrl()}/cigen`} label="cigen.yml" />
      <p>
        An organization&rsquo;s passes show here once the VisualCI GitHub App is installed on it. Its admins can then
        purge them.
      </p>
      <a className="btn btn-secondary" href="/github/install/another">
        <GithubLogoIcon size={15} aria-hidden /> Install the GitHub App on an organization
      </a>
    </Empty>
  )
}

/** One owner: what it holds against its limit, its repositories, and purging them all. */
function Owner({ owner, search }: { owner: CigenOwner; search: CigenSearch }) {
  const [purging, setPurging] = useState<PendingPurge | null>(null)
  const opened = owner.repositories.find((r) => String(r.id) === search.repository)
  return (
    <section className="panel cigen-owner">
      <div className="section-head">
        <h2>
          {owner.login} {owner.kind === 'Organization' ? <Pill>Organization</Pill> : <Pill>Your account</Pill>}
          {/* unshot: the View only pill's hint, shown on hover */}
          {!owner.manage && <Pill hint="Only the organization's admins purge passes and change trusted refs.">View only</Pill>}
        </h2>
        {owner.manage && (
          <Button
            size="sm"
            variant="ghost"
            onClick={() => setPurging({ what: {}, title: `Purge all of ${owner.login}’s passes?`, passes: owner.passes })}
          >
            Purge all
          </Button>
        )}
      </div>
      <CigenPurgeDialog owner={owner.id} pending={purging} onClose={() => setPurging(null)} />
      <p className="muted">
        {count(owner.passes)} of {count(owner.cap)} passes held · {count(owner.recorded_today)} recorded in the last 24
        hours
      </p>
      <div className="table-wrap">
        <table className="tbl">
          <thead>
            <tr>
              <th>Repository</th>
              <th className="num">Passes</th>
              <th className="num hide-sm">Trusted</th>
              <th className="hide-sm">Trusted refs</th>
              <th className="hide-sm">Newest</th>
            </tr>
          </thead>
          <tbody>
            {owner.repositories.map((r) => (
              <tr key={r.id} aria-current={r === opened || undefined}>
                <td>
                  <Link to="/account/cigen" search={{ repository: String(r.id) }} className="mono">
                    {r.name ?? `Repository ${r.id}`}
                  </Link>
                </td>
                <td className="num">{count(r.passes)}</td>
                <td className="num hide-sm">{count(r.trusted)}</td>
                <td className="hide-sm mono muted">{r.trusted_refs.length > 0 ? r.trusted_refs.join(', ') : '—'}</td>
                <td className="hide-sm muted">
                  <Ago at={r.newest} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {opened && <CigenRepository owner={owner} repository={opened} search={search} />}
    </section>
  )
}
