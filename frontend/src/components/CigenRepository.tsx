import { Link, useNavigate } from '@tanstack/react-router'
import { type FormEvent, type ReactNode, useState } from 'react'
import { XIcon } from '@phosphor-icons/react'
import {
  type CigenOwner,
  type CigenPass,
  type CigenRepository as Repository,
  type CigenWhy,
  useCigenPasses,
  useCigenTrustedRefs,
  useCigenWhy,
} from '../api/cigen'
import { errorMessage } from '../api/client'
import { type PendingPurge, CigenPurgeDialog } from './CigenPurgeDialog'
import type { CigenSearch } from '../pages/CigenPage'
import { Ago, Button, ErrorBox, Field, Pill, Skeleton } from './ui'

const short = (sha: string) => sha.slice(0, 7)
/** A key's hash cut short: the rest of the key names the scheme, generation and job. */
const shortKey = (key: string) => key.replace(/[0-9a-f]{64}$/, (h) => `${h.slice(0, 12)}…`)

/** A section's query: a skeleton while it loads, the error when it fails, else `children` with its data. */
function Loaded<T>({ query, children }: { query: { data?: T; error: unknown }; children: (data: T) => ReactNode }) {
  if (query.data !== undefined) return children(query.data)
  return query.error ? <ErrorBox error={query.error} /> : <Skeleton lines={2} />
}

/** One repository's passes, opened from the owner's table: trusted refs, why a job ran, its passes and purges. */
export function CigenRepository({ owner, repository, search }: { owner: CigenOwner; repository: Repository; search: CigenSearch }) {
  const name = repository.name ?? `Repository ${repository.id}`
  return (
    <div className="cigen-repository">
      <div className="section-head">
        <h3 className="mono">{name}</h3>
        <Link to="/account/cigen" className="btn btn-ghost btn-sm" aria-label={`Close ${name}`}>
          <XIcon size={14} aria-hidden /> Close
        </Link>
      </div>
      <TrustedRefs owner={owner} repository={repository} />
      <Why owner={owner} repository={repository} search={search} />
      <Passes owner={owner} repository={repository} search={search} />
      {owner.manage && <Purges owner={owner} repository={repository} job={search.job ?? ''} />}
    </div>
  )
}

function TrustedRefs({ owner, repository }: { owner: CigenOwner; repository: Repository }) {
  const save = useCigenTrustedRefs(owner.id, repository.id)
  const [editing, setEditing] = useState<string | null>(null)
  const refs = repository.trusted_refs
  const withoutApp = owner.manage
    ? // unshot: a manager's version of the note; the shot (app/account/cigen/view-only) is a viewer's
      'Without the App, list the branch here.'
    : `Without the App, ${owner.login}’s admins can list the branch here.`
  const submit = (e: FormEvent) => {
    e.preventDefault()
    const patterns = (editing ?? '').split(/[\s,]+/).filter(Boolean)
    save.mutate(patterns, { onSuccess: () => setEditing(null) })
  }
  return (
    <div className="cigen-block">
      <h4>Trusted refs</h4>
      <p className="hint">
        Pushes to these branches record trusted passes, like pushes to the default branch. <code>release/*</code> is
        every branch starting with <code>release/</code>.
      </p>
      {repository.trusted === 0 && refs.length === 0 && (
        <p className="notice">
          No trusted passes yet. A push to the default branch records them when its jobs pass. VisualCI reads a private
          repository&rsquo;s default branch through the GitHub App. {withoutApp}
        </p>
      )}
      {editing === null ? (
        <p>
          {refs.length > 0 ? <span className="mono">{refs.join(', ')}</span> : <span className="muted">None listed.</span>}{' '}
          {owner.manage && (
            <Button size="sm" variant="ghost" onClick={() => setEditing(refs.join('\n'))}>
              Edit trusted refs
            </Button>
          )}
        </p>
      ) : (
        <form onSubmit={submit}>
          <Field label="Branches, one a line" htmlFor="trusted-refs" error={save.error ? errorMessage(save.error) : undefined}>
            <textarea
              id="trusted-refs"
              className="input mono"
              rows={4}
              value={editing}
              placeholder={'main\nrelease/*'}
              onChange={(e) => setEditing(e.target.value)}
            />
          </Field>
          <div className="form-actions">
            <Button type="submit" variant="primary" size="sm" loading={save.isPending}>
              Save trusted refs
            </Button>
            <Button type="button" size="sm" variant="ghost" onClick={() => setEditing(null)}>
              Cancel
            </Button>
          </div>
        </form>
      )}
    </div>
  )
}

function Why({ owner, repository, search }: { owner: CigenOwner; repository: Repository; search: CigenSearch }) {
  const navigate = useNavigate()
  const [key, setKey] = useState(search.why ?? '')
  const asked = search.why ?? ''
  const q = useCigenWhy(owner.id, repository.id, asked)
  const ask = (e: FormEvent) => {
    e.preventDefault()
    navigate({ to: '/account/cigen', search: { ...search, why: key.trim() || undefined } })
  }
  return (
    <div className="cigen-block">
      <h4>Why did this job run?</h4>
      <form className="input-row" onSubmit={ask}>
        <input
          aria-label="The job's key"
          className="input mono"
          value={key}
          placeholder="cigen/1/0/test/9f2c…"
          onChange={(e) => setKey(e.target.value)}
        />
        <Button type="submit" size="sm">
          Look it up
        </Button>
      </form>
      <p className="hint">cigen prints each job&rsquo;s key in the plan job&rsquo;s log.</p>
      {asked && <Loaded query={q}>{(w) => <WhyAnswer why={w} />}</Loaded>}
    </div>
  )
}

/** What the store held for a key, in words: a pass, or what happened to it. */
function WhyAnswer({ why }: { why: CigenWhy }) {
  const live = why.passes[0]
  if (live) {
    return (
      <p className="notice">
        {/* unshot: the answer for a key the store holds; the shot (app/account/cigen/why) is of a purged one */}
        {live.trusted ? 'A trusted pass' : `A pass for ${live.ref}`} from commit <span className="mono">{short(live.sha)}</span>,
        {/* unshot: the same answer's second line */}
        recorded <Ago at={live.recorded_at} />. A run that reads {live.trusted ? 'trusted passes' : 'that ref'} skips this job.
      </p>
    )
  }
  const last = why.events[0]
  const newest = why.newest_of_job
  return (
    <div className="notice">
      <p>
        <strong>No pass for this key.</strong>{' '}
        {last?.kind === 'purged' && (
          <>
            {/* unshot: "Someone" names a purge whose person was deleted since; the shot's purge names its person */}
            {last.by ?? 'Someone'} purged it <Ago at={last.at} />.
          </>
        )}
        {last?.kind === 'expired' && (
          <>
            {/* unshot: the lookup's other answers (expired, past 30 days, never recorded); the shot is of a purged key */}
            It expired <Ago at={last.at} />, 30 days after a run last found it.
          </>
        )}
        {last?.kind === 'recorded' && (
          <>
            {/* unshot: the lookup's other answers; the shot is of a purged key */}
            Its pass from <Ago at={last.at} /> is past 30 days and waiting to be deleted.
          </>
        )}
        {/* unshot: the lookup's other answers; the shot is of a purged key */}
        {!last && 'No run has recorded it in the last 30 days.'}
      </p>
      {newest && (
        <p>
          The job&rsquo;s newest trusted pass has another key, from commit <span className="mono">{short(newest.sha)}</span>{' '}
          (<Ago at={newest.recorded_at} />): its inputs changed since then.
        </p>
      )}
    </div>
  )
}

function Passes({ owner, repository, search }: { owner: CigenOwner; repository: Repository; search: CigenSearch }) {
  const navigate = useNavigate()
  const job = search.job ?? ''
  const q = useCigenPasses(owner.id, repository.id, job)
  const [filter, setFilter] = useState(job)
  const narrow = (e: FormEvent) => {
    e.preventDefault()
    navigate({ to: '/account/cigen', search: { ...search, job: filter.trim() || undefined } })
  }
  return (
    <div className="cigen-block">
      <h4>{job ? `Passes of ${job}` : 'Newest passes'}</h4>
      <form className="input-row" onSubmit={narrow}>
        <input aria-label="Job" className="input mono" value={filter} placeholder="Job, such as test" onChange={(e) => setFilter(e.target.value)} />
        <Button type="submit" size="sm">
          Show the job&rsquo;s passes
        </Button>
      </form>
      <Loaded query={q}>{(d) => <PassTable passes={d.passes} />}</Loaded>
    </div>
  )
}

function PassTable({ passes }: { passes: CigenPass[] }) {
  // unshot: a job filter that matches no pass; the shots filter on a job that has passes
  if (passes.length === 0) return <p className="muted">No passes.</p>
  return (
    <div className="table-wrap">
      <table className="tbl">
        <thead>
          <tr>
            <th>Key</th>
            <th>Scope</th>
            <th className="hide-sm">Commit</th>
            <th className="hide-sm">Recorded</th>
          </tr>
        </thead>
        <tbody>
          {passes.map((p) => (
            <tr key={`${p.key}:${p.ref}`}>
              <td className="mono cigen-key">{shortKey(p.key)}</td>
              <td className="cigen-scope">{p.trusted ? <Pill tone="accent">trusted</Pill> : <span className="mono muted">{p.ref}</span>}</td>
              <td className="hide-sm mono">
                {p.run_url ? <a href={p.run_url}>{short(p.sha)}</a> : short(p.sha)}
              </td>
              <td className="hide-sm muted">
                <Ago at={p.recorded_at} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}


/** Purge the repository's passes, each way its own action: the job shown, keys under a prefix, or all of them. */
function Purges({ owner, repository, job }: { owner: CigenOwner; repository: Repository; job: string }) {
  const [prefix, setPrefix] = useState('')
  const [purging, setPurging] = useState<PendingPurge | null>(null)
  const repository_id = String(repository.id)
  const name = repository.name ?? `repository ${repository.id}`
  return (
    <div className="cigen-block cigen-purges">
      <h4>Purge passes</h4>
      <p className="hint">The jobs whose passes go run again on their next push.</p>
      {job && (
        <div>
          <Button size="sm" variant="danger" onClick={() => setPurging({ what: { repository_id, job }, title: `Purge every pass of ${job} in ${name}?` })}>
            Purge {job}&rsquo;s passes
          </Button>
        </div>
      )}
      <form
        className="input-row"
        onSubmit={(e) => {
          e.preventDefault()
          const p = prefix.trim()
          if (p) setPurging({ what: { repository_id, prefix: p }, title: `Purge the passes in ${name} whose keys start ${p}?` })
        }}
      >
        <input aria-label="Key prefix" className="input mono" value={prefix} placeholder="cigen/1/0/test/" onChange={(e) => setPrefix(e.target.value)} />
        <Button type="submit" size="sm" variant="danger" disabled={!prefix.trim()}>
          Purge by key prefix
        </Button>
      </form>
      <div>
        <Button
          size="sm"
          variant="danger"
          onClick={() => setPurging({ what: { repository_id }, title: `Purge all of ${name}’s passes?`, passes: repository.passes })}
        >
          Purge this repository
        </Button>
      </div>
      <CigenPurgeDialog owner={owner.id} pending={purging} onClose={() => setPurging(null)} />
    </div>
  )
}
