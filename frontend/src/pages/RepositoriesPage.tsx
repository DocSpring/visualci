import { useEffect, useState } from 'react'
import { Link, getRouteApi, useNavigate } from '@tanstack/react-router'
import { ArrowRightIcon, CaretLeftIcon, CaretRightIcon, LockSimpleIcon, MagnifyingGlassIcon } from '@phosphor-icons/react'
import { useImportRepositories, useOrg, useRepositoryImport, useRepositoryPicker } from '../api/hooks'
import type { PickerRepository, RepositoryImport } from '../api/types'
import { QueryState } from '../components/QueryState'
import { Button, Empty, Pill } from '../components/ui'

const route = getRouteApi('/_app/$org/repositories')

/** The most repositories one pick makes into projects (the server's IMPORT_LIMIT). */
const PICK_LIMIT = 50

/**
 * The repository picker: the repositories the person can reach through the organization's GitHub App installations
 * (from their last GitHub sign-in), searched and paged on the server. The ones they pick become projects in the
 * background, with progress here, then the checklist's next step.
 */
export function RepositoriesPage() {
  const { org } = route.useParams()
  const search = route.useSearch()
  const navigate = useNavigate({ from: '/$org/repositories' })
  const orgQ = useOrg(org)
  const picker = useRepositoryPicker(org, search)
  const start = useImportRepositories(org)
  const [picked, setPicked] = useState<Map<string, string>>(new Map())
  const [importId, setImportId] = useState<number | null>(null)
  const [query, setQuery] = useState(search.q ?? '')
  const running = picker.data?.running ?? null
  const progress = useRepositoryImport(org, importId ?? running?.id ?? null)

  // The search box updates the URL a moment after typing stops, back to the first page
  useEffect(() => {
    const t = setTimeout(() => {
      if ((search.q ?? '') !== query) navigate({ search: (s) => ({ ...s, q: query || undefined, page: undefined }), replace: true })
    }, 250)
    return () => clearTimeout(t)
  }, [query, search.q, navigate])

  if (!orgQ.data || !picker.data) return <QueryState error={orgQ.error ?? picker.error} isPending={orgQ.isPending || picker.isPending} />
  const o = orgQ.data
  const p = picker.data
  const shown = progress.data ?? (importId == null ? running : null)
  if (shown) return <Progress org={org} orgName={o.name} state={shown} onMore={() => setImportId(null)} />

  const pages = Math.max(1, Math.ceil(p.total / p.per_page))
  const from = p.total === 0 ? 0 : (p.page - 1) * p.per_page + 1
  const to = Math.min(p.total, p.page * p.per_page)
  const toggle = (r: PickerRepository) =>
    setPicked((m) => {
      const next = new Map(m)
      if (next.has(r.repository_id)) next.delete(r.repository_id)
      else if (next.size < PICK_LIMIT) next.set(r.repository_id, r.full_name)
      return next
    })
  const account = p.installations.find((i) => i.installation_id === search.installation)
  const refresh = `/auth/github?return_to=${encodeURIComponent(`/${org}/repositories${search.installation ? `?installation=${search.installation}` : ''}`)}`

  return (
    <div className="page picker-page">
      <div className="page-head">
        <div>
          <p className="picker-back">
            <Link to="/$org" params={{ org }}>
              {o.name}
            </Link>
          </p>
          <h1>Add repositories</h1>
          <p className="muted">
            Pick the repositories to test{account ? ` from ${account.account_login}` : ''}. Each one becomes a project in {o.name}, with
            checks on its pull requests.
          </p>
        </div>
      </div>

      {p.installations.length > 1 && (
        <div className="seg seg-sm picker-accounts" role="tablist" aria-label="GitHub account">
          <Link to="/$org/repositories" params={{ org }} search={{}} role="tab" aria-selected={!search.installation} className="seg-btn">
            All accounts
          </Link>
          {p.installations.map((i) => (
            <Link
              key={i.installation_id}
              to="/$org/repositories"
              params={{ org }}
              search={{ installation: i.installation_id }}
              role="tab"
              aria-selected={search.installation === i.installation_id}
              className="seg-btn"
            >
              {i.account_login}
            </Link>
          ))}
        </div>
      )}

      <div className="picker-tools">
        <label className="picker-search">
          <MagnifyingGlassIcon size={16} aria-hidden />
          <span className="sr-only">Search repositories</span>
          <input className="input" type="search" placeholder="Search repositories" value={query} onChange={(e) => setQuery(e.target.value)} />
        </label>
        <span className="muted picker-count">
          {p.total === 0 ? 'No repositories' : `${from}–${to} of ${p.total}`}
        </span>
        <span className="pager">
          <button
            type="button"
            className="icon-btn"
            aria-label="Previous page"
            disabled={p.page <= 1}
            onClick={() => navigate({ search: (s) => ({ ...s, page: p.page - 1 > 1 ? p.page - 1 : undefined }) })}
          >
            <CaretLeftIcon size={15} />
          </button>
          <span className="mono muted pager-pos">
            {p.page}/{pages}
          </span>
          <button
            type="button"
            className="icon-btn"
            aria-label="Next page"
            disabled={p.page >= pages}
            onClick={() => navigate({ search: (s) => ({ ...s, page: p.page + 1 }) })}
          >
            <CaretRightIcon size={15} />
          </button>
        </span>
      </div>

      {p.total === 0 ? (
        <Empty title={p.query ? `Nothing matches “${p.query}”` : 'No repositories yet'}>
          {!p.query && (
            <p className="muted">
              Your last GitHub sign-in didn’t list any repositories for {o.name}. If you’ve just installed the App or given it
              more repositories, refresh the list.
            </p>
          )}
          {!p.query && (
            <a className="btn btn-primary" href={refresh}>
              Refresh from GitHub
            </a>
          )}
        </Empty>
      ) : (
        <ul className="picker-list" aria-label="Repositories">
          {p.repositories.map((r) => (
            <li key={`${r.installation_id}-${r.repository_id}`} className={r.can_add ? 'picker-row' : 'picker-row picker-row-off'}>
              <label>
                <input
                  type="checkbox"
                  checked={picked.has(r.repository_id) || r.project != null}
                  disabled={!r.can_add || (!picked.has(r.repository_id) && picked.size >= PICK_LIMIT)}
                  onChange={() => toggle(r)}
                />
                <span className="mono picker-name">{r.full_name}</span>
                {r.private && (
                  <span className="muted picker-private" title="Private repository">
                    <LockSimpleIcon size={13} aria-label="Private" />
                  </span>
                )}
              </label>
              <span className={r.can_add || r.project || r.archived ? 'picker-state' : 'picker-state picker-state-note'}>
                {rowState(org, r)}
              </span>
            </li>
          ))}
        </ul>
      )}

      <p className="muted picker-foot">
        Missing one? <a href={refresh}>Refresh the list from GitHub</a>, or{' '}
        <a href={o.setup.install_url}>install the App on another account</a>.
      </p>

      <div className="picker-bar" aria-live="polite">
        <span>
          {picked.size === 0 ? 'Nothing picked yet' : `${picked.size} picked`}
          {picked.size >= PICK_LIMIT && <span className="muted"> (at most {PICK_LIMIT} at a time)</span>}
        </span>
        {start.error && (
          <span className="field-error" role="alert">
            {start.error.message}
          </span>
        )}
        <Button
          variant="primary"
          disabled={picked.size === 0}
          loading={start.isPending}
          onClick={() =>
            start.mutate([...picked.keys()], {
              onSuccess: (r) => {
                setPicked(new Map())
                setImportId(r.id)
              },
            })
          }
        >
          {picked.size <= 1 ? 'Add repository' : `Add ${picked.size} repositories`}
        </Button>
      </div>
    </div>
  )
}

/** Why a row can or can't be picked. */
function rowState(org: string, r: PickerRepository) {
  if (r.project)
    return (
      <Link to="/$org/$project" params={{ org, project: r.project }}>
        Already a project
      </Link>
    )
  if (r.archived) return <span className="muted">Archived</span>
  if (!r.can_add)
    return (
      <span className="muted">
        {r.permission.charAt(0).toUpperCase() + r.permission.slice(1)} access: an admin or maintainer adds it
      </span>
    )
  return <Pill tone="neutral">{r.permission}</Pill>
}

/** A pick being made into projects: how far it's got, then the next step. */
function Progress({ org, orgName, state, onMore }: { org: string; orgName: string; state: RepositoryImport; onMore: () => void }) {
  const navigate = useNavigate()
  const done = state.linked.length + state.skipped.length
  const first = state.linked[0]?.project
  return (
    <div className="page picker-page">
      <div className="page-head">
        <div>
          <p className="picker-back">
            <Link to="/$org" params={{ org }}>
              {orgName}
            </Link>
          </p>
          <h1>{state.finished ? (state.linked.length === 1 ? 'Added 1 project' : `Added ${state.linked.length} projects`) : 'Adding repositories'}</h1>
        </div>
      </div>
      <div className="panel picker-progress" aria-live="polite">
        <p>
          {state.finished ? `${done} of ${state.total} done.` : `${done} of ${state.total} done. Each takes a few seconds.`}
        </p>
        <progress max={state.total} value={done} aria-label="Repositories added" />
        <ul className="picker-done">
          {state.linked.map((l) => (
            <li key={l.repository}>
              <span className="mono">{l.repository}</span>{' '}
              <ArrowRightIcon size={12} aria-hidden />{' '}
              <Link to="/$org/$project" params={{ org, project: l.project }}>
                {l.project}
              </Link>
            </li>
          ))}
          {state.skipped.map((s) => (
            <li key={s.repository}>
              <span className="mono">{s.repository}</span> <span className="muted">not added: {s.reason}</span>
            </li>
          ))}
        </ul>
        {state.error && (
          <p className="field-error" role="alert">
            Stopped: {state.error}
          </p>
        )}
        {state.finished && (
          <div className="setup-row">
            {first && (
              <Button variant="primary" onClick={() => navigate({ to: '/$org', params: { org }, search: { setup: 'add_to_ci' } })}>
                Next: add VisualCI to CI
              </Button>
            )}
            <Button onClick={onMore}>Add more repositories</Button>
          </div>
        )}
      </div>
    </div>
  )
}
