import { useEffect, useRef, useState } from 'react'
import { Link, getRouteApi, useNavigate } from '@tanstack/react-router'
import { ArrowRightIcon, CaretLeftIcon, CaretRightIcon, LockSimpleIcon, MagnifyingGlassIcon } from '@phosphor-icons/react'
import { useImportRepositories, useMe, useOrg, useRepositoryImport, useRepositoryPicker, useRetryImport } from '../api/hooks'
import type { PickerRepository, RepositoryImport, SetupStepKey } from '../api/types'
import { errorMessage } from '../api/client'
import { QueryState } from '../components/QueryState'
import { Button, Empty, Help } from '../components/ui'
import { GithubSyncNotice } from '../components/GithubSyncNotice'
import { PickerFoot } from '../components/PickerFoot'
import { PickerHead } from '../components/PickerHead'
import { PickerNotes } from '../components/PickerNotes'
import { Tooltip } from '../components/Tooltip'
import { ForgejoAddPage } from './ForgejoAddPage'
import { GitlabAddPage } from './GitlabAddPage'

const route = getRouteApi('/_app/$org/repositories')

/** The most repositories one pick makes into projects (the server's IMPORT_LIMIT). */
const PICK_LIMIT = 500

/**
 * Add repositories: GitHub's picker, or the GitLab or Codeberg page for someone signed in with only that forge and for
 * anyone who asked for it (`source=gitlab` or `source=forgejo`, linked from the picker).
 */
export function RepositoriesPage() {
  const { org } = route.useParams()
  const search = route.useSearch()
  const me = useMe()
  if (!me.data) return <QueryState error={me.error} isPending={me.isPending} />
  const forges = new Set((me.data.user?.identities ?? []).map((i) => i.forge))
  const onlyForgejo = forges.has('forgejo') && !forges.has('github') && !forges.has('gitlab')
  if (search.source === 'forgejo' || (onlyForgejo && search.source !== 'gitlab')) {
    return <ForgejoAddPage org={org} withOthers={forges.has('github') || forges.has('gitlab')} />
  }
  if (search.source === 'gitlab' || (forges.has('gitlab') && !forges.has('github'))) {
    return <GitlabAddPage org={org} waiting={search.waiting} withGithub={forges.has('github')} />
  }
  return <GithubPicker withGitlab={forges.has('gitlab')} withForgejo={forges.has('forgejo')} />
}

/**
 * The repository picker: the repositories the person can reach through the organization's GitHub App installations
 * (from their last GitHub sign-in), searched and paged on the server. The ones they pick become projects in the
 * background, with progress here, then the checklist's next step.
 */
function GithubPicker({ withGitlab, withForgejo }: { withGitlab: boolean; withForgejo: boolean }) {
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

  // An installation that covers only the repositories picked on GitHub's install page: they come ticked, once, so
  // nobody picks the same ones twice (sc-11286). An "All repositories" installation is a real choice: nothing's ticked.
  // The one repository of a picker that lists only one comes ticked too, from any link, so the only step left is Add
  // (user 25, 30 Dec 2026, came back to it from the organization's page)
  const [ticked, setTicked] = useState<string | null>(null)
  const [tickedOnly, setTickedOnly] = useState<string | null>(null)
  const first = !search.q && !search.page
  const tick = first && search.installation ? search.installation : null
  const listed = picker.data
  const only = first && listed?.total === 1 && listed.repositories[0]?.can_add ? listed.repositories[0] : null
  if (listed && tick && ticked !== tick && listed.installations.find((i) => i.installation_id === tick)?.selected) {
    setTicked(tick)
    const next = new Map(picked)
    for (const r of listed.repositories) if (r.can_add && next.size < PICK_LIMIT) next.set(r.repository_id, r.full_name)
    setPicked(next)
  } else if (only && tickedOnly !== only.repository_id) {
    setTickedOnly(only.repository_id)
    if (!picked.has(only.repository_id)) setPicked(new Map(picked).set(only.repository_id, only.full_name))
  }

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
  const bare = p.total === 0 && !p.query && !query
  const shown = progress.data ?? (importId == null ? running : null)
  // The pick stays as it was until the importer replaces the picker, and is cleared only on coming back for more
  if (shown) {
    const more = () => {
      setPicked(new Map())
      setImportId(null)
    }
    return <Progress org={org} orgName={o.name} next={o.setup.next} state={shown} onMore={more} />
  }
  const adding = start.isPending || (importId != null && !progress.error)
  const addError = start.error ?? (importId != null ? progress.error : null)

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
  const pickable = p.repositories.filter((r) => r.can_add)
  const pickedHere = pickable.filter((r) => picked.has(r.repository_id)).length
  const allHere = pickable.length > 0 && pickedHere === pickable.length
  const toggleAll = () =>
    setPicked((m) => {
      const next = new Map(m)
      if (allHere) for (const r of pickable) next.delete(r.repository_id)
      else for (const r of pickable) if (next.size < PICK_LIMIT) next.set(r.repository_id, r.full_name)
      return next
    })
  const account = p.installations.find((i) => i.installation_id === search.installation)
  const refresh = `/auth/github?return_to=${encodeURIComponent(`/${org}/repositories${search.installation ? `?installation=${search.installation}` : ''}`)}`

  return (
    <div className="page picker-page">
      <PickerHead org={org} orgName={o.name} title="Add repositories">
            Pick the repositories to test{account ? ` from ${account.account_login}` : ''}. Each one becomes a project in {o.name}, with
            checks on its pull requests.{account?.selected && ' The ones you picked on GitHub are ticked.'}
          </PickerHead>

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

      <GithubSyncNotice sync={p.sync} signIn={refresh} what="repositories" />

      {/* With no repositories and no search there's nothing to search, page or pick: only the card's way out */}
      {!bare && (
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
      )}

      <PickerNotes picker={p} installation={search.installation} signIn={refresh} />

      {p.total === 0 && !p.query && p.sync === 'syncing' ? null : p.total === 0 ? (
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
          {pickable.length > 0 && (
            <li className="picker-row picker-head">
              <label>
                <PageCheckbox
                  checked={allHere}
                  mixed={pickedHere > 0 && !allHere}
                  disabled={!allHere && picked.size >= PICK_LIMIT}
                  onChange={toggleAll}
                />
                <span className="muted">{allHere ? 'Clear this page' : `Pick all ${pickable.length} on this page`}</span>
              </label>
            </li>
          )}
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
                  <Tooltip content="A private repository.">
                    <span className="muted picker-private">
                      <LockSimpleIcon size={13} aria-label="Private" />
                    </span>
                  </Tooltip>
                )}
              </label>
              {!r.can_add && <span className="picker-state">{rowState(org, r)}</span>}
            </li>
          ))}
        </ul>
      )}

      {withGitlab && (
        <p className="picker-switch">
          <Link to="/$org/repositories" params={{ org }} search={{ source: 'gitlab' }}>
            Add a GitLab project instead
          </Link>
        </p>
      )}
      {withForgejo && (
        <p className="picker-switch">
          <Link to="/$org/repositories" params={{ org }} search={{ source: 'forgejo' }}>
            Add a Codeberg repository instead
          </Link>
        </p>
      )}

      <PickerFoot org={org} installations={p.installations} inView={account ?? (p.installations.length === 1 ? p.installations[0] : undefined)} refresh={refresh} refreshOffered={bare} />

      {(p.total > 0 || picked.size > 0) && (
      <div className="picker-bar" aria-live="polite">
        <span>
          {picked.size === 0 ? 'Nothing picked yet' : `${picked.size} picked`}
          {/* unshot: shows only with 500 repositories picked, a page too long to shoot */}
          {picked.size >= PICK_LIMIT && <span className="muted"> (at most {PICK_LIMIT} at a time)</span>}
        </span>
        {addError && (
          <span className="field-error" role="alert">
            {addError.message}
          </span>
        )}
        <Button
          variant="primary"
          disabled={picked.size === 0}
          loading={adding}
          onClick={() => start.mutate([...picked.keys()], { onSuccess: (r) => setImportId(r.id) })}
        >
          {/* unshot: Adding… shows only while the pick is sent, a request of under a second */}
          {adding ? 'Adding…' : picked.size === 1 ? 'Add 1 repository' : picked.size === 0 ? 'Add repositories' : `Add ${picked.size} repositories`}
        </Button>
      </div>
      )}
    </div>
  )
}

/** Why a row can't be picked: a short label, with the explanation in a tooltip. */
function rowState(org: string, r: PickerRepository) {
  if (r.project)
    return (
      <Link to="/$org/$project" params={{ org, project: r.project }}>
        Already a project
      </Link>
    )
  if (r.archived) return <span className="muted">Archived</span>
  return (
    <span className="muted picker-needs">
      Needs admin
      <Help label="Why can't I add it?">
        Only an admin or maintainer of the repository can add it. You have {r.permission} access.
      </Help>
    </span>
  )
}

/** The list's select-all box: ticked when every pickable row on the page is, half-ticked when some are. */
function PageCheckbox({ checked, mixed, disabled, onChange }: { checked: boolean; mixed: boolean; disabled: boolean; onChange: () => void }) {
  const box = useRef<HTMLInputElement>(null)
  useEffect(() => {
    if (box.current) box.current.indeterminate = mixed
  }, [mixed])
  return <input ref={box} type="checkbox" checked={checked} disabled={disabled} onChange={onChange} aria-label="Pick every repository on this page" />
}

const NEXT: Record<Exclude<SetupStepKey, 'install_github_app' | 'add_gitlab_project' | 'add_forgejo_project'>, string> = {
  connect_agent: 'Next: connect your coding agent',
  add_to_ci: 'Next: add VisualCI to CI',
  review_changes: 'Next: review your first changes',
}

function heading(state: RepositoryImport, done: number) {
  if (state.error) return `Stopped after ${done} of ${state.total}`
  if (!state.finished) return 'Adding repositories'
  return state.linked.length === 1 ? 'Added 1 project' : `Added ${state.linked.length} projects`
}

/** A pick being made into projects: how far it's got, then the next step. */
function Progress({ org, orgName, next, state, onMore }: { org: string; orgName: string; next: SetupStepKey | null; state: RepositoryImport; onMore: () => void }) {
  const navigate = useNavigate()
  const retry = useRetryImport(org)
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
          <h1>{heading(state, done)}</h1>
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
        {retry.isError && <p className="field-error">{errorMessage(retry.error)}</p>}
        {state.finished && state.error && (
          <div className="setup-row">
            <Button variant="primary" loading={retry.isPending} onClick={() => retry.mutate(state.id)}>
              Retry
            </Button>
            <Button onClick={onMore}>Add more repositories</Button>
          </div>
        )}
        {state.finished && !state.error && (
          <div className="setup-row">
            {/* Two ways in, as equals, before either is set up: a coding agent, or CI by hand */}
            {first && next === 'connect_agent' ? (
              <>
                <Button variant="primary" onClick={() => navigate({ to: '/$org', params: { org }, search: { setup: 'connect_agent' } })}>
                  Connect your coding agent
                </Button>
                <Button variant="primary" onClick={() => navigate({ to: '/$org', params: { org }, search: { setup: 'add_to_ci' } })}>
                  Add VisualCI to CI yourself
                </Button>
              </>
            ) : first && next && next in NEXT ? (
              <Button variant="primary" onClick={() => navigate({ to: '/$org', params: { org }, search: { setup: next } })}>
                {NEXT[next as keyof typeof NEXT]}
              </Button>
            ) : (
              // The organization's setup is done (an earlier project's), but this project has no CI yet: its page
              // says how. A stranger run on 14 Dec 2026 found no way on here.
              first && (
                <Button variant="primary" onClick={() => navigate({ to: '/$org/$project', params: { org, project: first } })}>
                  Next: add {first} to CI
                </Button>
              )
            )}
            <Button onClick={onMore}>Add more repositories</Button>
          </div>
        )}
      </div>
    </div>
  )
}
