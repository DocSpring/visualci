import { type ReactNode, useEffect, useMemo, useState } from 'react'
import { Link, getRouteApi } from '@tanstack/react-router'
import {
  ArrowBendDownRightIcon,
  CheckIcon,
  DownloadSimpleIcon,
  GitBranchIcon,
  GitCommitIcon,
  GitPullRequestIcon,
  XIcon,
} from '@phosphor-icons/react'
import { useBuild } from '../api/build'
import { type Download, useDownload, useProject, useReview } from '../api/hooks'
import type { BuildDetail, BuildReview, SnapshotRow, SnapshotState } from '../api/types'
import { QueryState } from '../components/QueryState'
import { BuildSkeleton } from '../components/PageSkeletons'
import { useExpiredRefetch } from '../components/PresignedImg'
import { RejectedNotice } from '../components/RejectedNotice'
import { Ago, BuildResult, Button, CodeBlock, Help, Pill, Spinner, SteadyLabel, type Tone } from '../components/ui'
import { toastFailed } from '../components/Toast'
import { ReviewNoteButton, ReviewNoteField, useReviewNote } from '../components/ReviewNote'
import { n, plural, shortSha } from '../lib/format'
import { KeptGroup, ThumbGrid, keptGroups } from '../components/Thumbs'
import { Hint, Tooltip } from '../components/Tooltip'
import { FollowsNotice, useShownBuild } from '../components/FollowsNotice'
import { SnapshotItem, isConfigItem } from '../components/SnapshotItem'
import { ChangeGroupItem } from '../components/ChangeGroupItem'
import { baselineBuild, environmentLabel, REVIEW_ORDERS, compareForReview, useReviewOrder } from '../lib/review'
import { withChangeGroups } from '../lib/changeGroups'
import { BranchName } from '../components/BranchName'
import { changeRequestWords } from '../lib/forges'
import { LOCAL } from '../lib/local'
import { LOCAL_APPROVE_HELP, LocalMeta, LocalTitle, StagedNotice } from '../local/LocalBuild'

// Notices only some builds show (a build's warnings, with their links and (?), and its unchanged groups) are kept out
// of every page's script (js-budget). Their module starts loading with this one, long before a build's data arrives,
// so they draw with the page rather than pushing it down after.
type Notices = typeof import('../components/BuildWarning')
let notices: Notices | undefined
const loadingNotices = import('../components/BuildWarning').then((m) => (notices = m))

/** What `show` draws from the notices' module: at once once it has loaded, else when it has. */
function Later({ show }: { show: (m: Notices) => ReactNode }) {
  const [m, setM] = useState(notices)
  useEffect(() => {
    if (!m) loadingNotices.then(setM)
  }, [m])
  return m ? show(m) : null
}

const route = getRouteApi('/_app/$org/$project/builds/$number')

const groups: { state: SnapshotState; title: string; tone: Tone }[] = [
  { state: 'changed', title: 'Changed', tone: 'changed' },
  { state: 'added', title: 'Added', tone: 'added' },
  { state: 'removed', title: 'Removed', tone: 'removed' },
  { state: 'failed', title: 'Failed', tone: 'removed' },
  { state: 'pending', title: 'Processing', tone: 'info' },
  { state: 'ignored', title: 'Ignored', tone: 'neutral' },
]

export function BuildPage() {
  const { org, project, number } = route.useParams()
  const q = useBuild(org, project, number)
  const projectQ = useProject(org, project)
  const { shown, reviewed } = useShownBuild(org, project, number, q)
  const review = useReview(org, project, shown)
  // The review's note (sc-8799): every review action on this page sends it, and it clears once one is made.
  const note = useReviewNote()
  const send = (v: { action: 'approve' | 'reject'; snapshot_ids?: string[]; only?: 'added' | 'changed' | 'matching'; group?: string; resolve?: boolean }) =>
    review.mutate({ ...v, note: note.value }, { onSuccess: reviewed(note.clear), onError: toastFailed })
  const onExpired = useExpiredRefetch(q.refetch)
  const [order, setOrder] = useReviewOrder()

  const byState = useMemo(() => {
    const m = new Map<SnapshotState, SnapshotRow[]>()
    for (const s of q.data?.snapshots ?? []) {
      // The base branch's changes the branch predates: their own group, below the build's own
      if (isConfigItem(s) || s.already_on_main) continue
      const list = m.get(s.state) ?? []
      list.push(s)
      m.set(s.state, list)
    }
    for (const list of m.values()) list.sort(compareForReview(order))
    return m
  }, [q.data, order])

  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} skeleton={<BuildSkeleton number={number} />} />
  const { build } = q.data
  const canReviewBuild = build.review_state === 'pending' && q.data.can_review !== false && !q.data.review_refused
  // The branch's open review notes (sc-11779): shown above the snapshots, and Approve resolves them with it.
  const noted = !!build.review_notes?.length
  // Each snapshot's own buttons: hidden for someone the project's approver lists leave out (review_refused says why)
  const canReviewSnapshots = q.data.can_review !== false && !q.data.review_refused
  const configItems = q.data.snapshots.filter(isConfigItem)
  const onMain = q.data.snapshots.filter((s) => s.already_on_main && !isConfigItem(s))
  const item = (s: SnapshotRow) => (
    <SnapshotItem key={s.id} org={org} project={project} build={build} s={s} onExpired={onExpired} review={review} send={send} canReview={canReviewSnapshots} held={noted ? HELD : undefined} />
  )
  // Changed snapshots that changed in exactly the same way are one row, reviewed at once (sc-12357)
  const snapList = (items: SnapshotRow[], grouped = false) => (
    <ul className="snap-list">
      {(grouped ? withChangeGroups(items, build.change_groups) : items.map((s) => ({ snapshot: s }))).map((e) =>
        'group' in e ? (
          <ChangeGroupItem key={e.group.id} build={build} group={e.group} members={e.members} onExpired={onExpired} review={review} send={send} canReview={canReviewSnapshots} held={noted ? HELD : undefined}>
            {e.members.map(item)}
          </ChangeGroupItem>
        ) : (
          item(e.snapshot)
        ),
      )}
    </ul>
  )
  const kept = keptGroups(byState.get('unchanged') ?? [], configItems.length > 0)
  const unchanged = kept.rest
  // Approving one kind of change at a time only helps when the build has more than one kind.
  const kindsOfChange = (['changed', 'added', 'removed'] as const).filter((k) => byState.get(k)?.length).length

  return (
    <div className="page page-wide">
      <div className="page-head build-head">
        <div className="build-title">
          <h1>
            {LOCAL ? <LocalTitle build={build} /> : <>Build <span className="mono">#{build.number}</span></>}
            {build.name !== 'default' && !LOCAL && <span className="mono muted build-name"> {build.name}</span>}
          </h1>
          <BuildResult build={build} />
        </div>
        {canReviewBuild && (
          <div className={noted ? 'build-actions noted' : 'build-actions'}>
            <ReviewNoteButton note={note} />
            <Button
              variant="danger"
              loading={review.isPending && review.variables?.action === 'reject' && !review.variables.snapshot_ids && !review.variables.only}
              onClick={() => send({ action: 'reject' })}
            >
              <XIcon size={15} weight="bold" /> Reject
            </Button>
            <Button
              variant="approve"
              loading={review.isPending && review.variables?.action === 'approve' && !review.variables.snapshot_ids && !review.variables.only}
              onClick={() => send({ action: 'approve', resolve: noted })}
            >
              <CheckIcon size={15} weight="bold" /> {noted ? 'Resolve and approve' : 'Approve all'}
            </Button>
            <Help>{LOCAL ? LOCAL_APPROVE_HELP : `Approved snapshots become the baseline for later builds on ${build.branch}.`}</Help>
          </div>
        )}
        {canReviewBuild && <ReviewNoteField note={note} />}
        {noted && <Later show={(m) => <m.ReviewNotes org={org} project={project} build={build.number} notes={build.review_notes!} canResolve={q.data.can_review !== false} />} />}
        {build.review_state === 'pending' && q.data.review_refused && <p className="muted review-refused">{q.data.review_refused}</p>}
      </div>

      {LOCAL ? <LocalMeta build={build} /> : <BuildMeta org={org} project={project} build={build} />}
      {LOCAL && <StagedNotice build={build} />}
      {baselineBuild(build) && (
        <p className="muted baseline-note">
          First build: nothing to compare <Help>What it sent becomes the baseline later builds compare with, so there&rsquo;s nothing to review.</Help>
        </p>
      )}

      {build.error && (
        <p className="notice labelled-notice" data-tone="removed">
          <strong>Build error:</strong> {build.error}
        </p>
      )}
      {build.rejected && <RejectedNotice rejected={build.rejected} />}
      {build.follows && <FollowsNotice org={org} project={project} build={build} follows={build.follows} />}
      {!build.follows && build.review_state === 'pending' && build.replaced_by ? (
        // One child: the notice is a flex row, which would space the link out from the words around it.
        <p className="notice">
          <span>
            <Link to="/$org/$project/builds/$number" params={{ org, project, number: build.replaced_by }}>
              Build #{build.replaced_by}
            </Link>{' '}
            is newer on this branch and waits for review in this one&rsquo;s place. Approving it settles this build too.
          </span>
        </p>
      ) : null}
      {build.warnings?.length ? (
        <Later show={(m) => <m.BuildWarnings org={org} project={project} warnings={build.warnings} />} />
      ) : null}
      {build.inherited && (
        <p className="notice labelled-notice">
          <strong>Not this {changeRequestWords(build.forge?.label).one}&rsquo;s:</strong>
          <span>
            {build.inherited.note}.{' '}
            <Link to="/$org/$project/builds/$number" params={{ org, project, number: build.inherited.build }}>
              Review them on #{build.inherited.build}
            </Link>
          </span>
        </p>
      )}
      {build.groups && build.groups.unchanged_groups > 0 && (
        <Later show={(m) => build.groups && <m.GroupsNotice org={org} project={project} groups={build.groups} />} />
      )}
      {build.notes && <p className="build-summary">{build.notes}</p>}

      <nav className="stat-strip" aria-label="Snapshots by state">
        {groups.map((g) => {
          const count = byState.get(g.state)?.length ?? 0
          if (!count) return null
          return (
            <a key={g.state} href={`#group-${g.state}`} className="stat-cell" data-tone={g.tone}>
              <b className="mono">{n(count)}</b>
              <span>{g.title.toLowerCase()}</span>
            </a>
          )
        })}
        {onMain.length > 0 && (
          <a href="#group-on-main" className="stat-cell" data-tone="neutral">
            <b className="mono">{n(onMain.length)}</b>
            <span>already on {onMain[0].already_on_main?.branch}</span>
          </a>
        )}
        {kept.groups.map((g) => (
          <a key={g.id} href={`#${g.id}`} className="stat-cell" data-tone={g.tone}>
            <b className="mono">{n(g.list.length)}</b>
            <span>{g.stat}</span>
          </a>
        ))}
        {unchanged.length > 0 && (
          <a href="#group-unchanged" className="stat-cell" data-tone="neutral">
            <b className="mono">{n(unchanged.length)}</b>
            <span>unchanged</span>
          </a>
        )}
        {configItems.length > 0 && (
          <a href="#group-config" className="stat-cell" data-tone="changed">
            <b className="mono">{n(configItems.length)}</b>
            {/* A build has one visualci.yml item at most (CONFIG_NAME, app/src/domain/snapshots.rs) */}
            <span>config change</span>
          </a>
        )}
        <span className="stat-cell">
          <b className="mono">{n(build.stats.total)}</b>
          <span>total</span>
        </span>
      </nav>


      {configItems.length > 0 && (
        <section id="group-config" className="snap-group">
          <h2 className="group-title">
            Config change <span className="muted mono">{configItems.length}</span>
            <Help>This build&rsquo;s visualci.yml could hide changes the base build would show.</Help>
          </h2>
          {snapList(configItems)}
        </section>
      )}

      {groups.map((g) => {
        const list = byState.get(g.state)
        if (!list?.length) return null
        return (
          <section key={g.state} id={`group-${g.state}`} className="snap-group">
            <div className="group-head">
              <h2 className="group-title">
                {g.title} <span className="muted mono">{list.length}</span>
                {g.state === 'changed' && list.length > 1 && (
                  <span className="seg seg-sm group-order" role="radiogroup" aria-label="Order">
                    {REVIEW_ORDERS.map((o) => (
                      <button key={o} type="button" role="radio" aria-checked={order === o} className="seg-btn" onClick={() => setOrder(o)}>
                        {o === 'change' ? 'Largest first' : 'Name'}
                      </button>
                    ))}
                  </span>
                )}
              </h2>
              {/* One cluster at the row's end, Download last: the approve buttons come and go without moving it. */}
              <div className="group-actions">
                {canReviewBuild && !noted && kindsOfChange > 1 && (g.state === 'changed' || g.state === 'added') && list.some((s) => !s.review) && (
                  <Button
                    size="sm"
                    variant="ghost"
                    loading={review.isPending && review.variables?.only === g.state}
                    onClick={() => send({ action: 'approve', only: g.state as 'changed' | 'added' })}
                  >
                    <CheckIcon size={14} weight="bold" /> Approve all {g.state}
                  </Button>
                )}
                {canReviewBuild && !noted && g.state === 'changed' && list.filter((s) => s.matches && !s.review).length > 1 && (
                  <Tooltip
                    content={`Approve every snapshot whose change is made only of changes already approved in ${changeRequestWords(build.forge?.label).many} that have merged.`}
                  >
                    <Button
                      size="sm"
                      variant="ghost"
                      loading={review.isPending && review.variables?.only === 'matching'}
                      onClick={() => send({ action: 'approve', only: 'matching' })}
                    >
                      <CheckIcon size={14} weight="bold" /> Approve all matching
                    </Button>
                  </Tooltip>
                )}
                {g.state === 'changed' && projectQ.data?.member !== false && !LOCAL && (
                  <DownloadChanged org={org} project={project} number={shown} count={list.length} />
                )}
              </div>
            </div>
            {snapList(list, g.state === 'changed')}
          </section>
        )
      })}

      {onMain.length > 0 && (
        <section id="group-on-main" className="snap-group">
          <h2 className="group-title">
            Already on {onMain[0].already_on_main?.branch} <span className="muted mono">{onMain.length}</span>
            <Help>
              {build.already_on_main} The branch is compared with {onMain[0].already_on_main?.branch} as it was when it left it.
            </Help>
          </h2>
          {snapList(onMain)}
        </section>
      )}

      {kept.groups.map((g) => (
        <KeptGroup key={g.id} group={g} org={org} project={project} number={shown} onExpired={onExpired} />
      ))}

      {unchanged.length > 0 && (
        <details id="group-unchanged" className="snap-group unchanged-group" open={unchanged.length === build.stats.total}>
          <summary className="group-title">
            Unchanged <span className="muted mono">{unchanged.length}</span>
          </summary>
          <ThumbGrid list={unchanged} org={org} project={project} number={shown} onExpired={onExpired} />
        </details>
      )}

      {build.stats.total === 0 && (
        <p className="muted">This build has no snapshots{build.state === 'receiving' ? ' yet' : ''}.</p>
      )}

      {(q.data.reviews?.length ?? 0) > 0 && <Reviews reviews={q.data.reviews ?? []} />}
    </div>
  )
}

/**
 * "Download images": the changed snapshots' base, head and diff images as one .tar.zst (sc-8869), for a close look at
 * a big build on disk. The server builds it in the background, then the browser downloads it.
 */
function DownloadChanged({ org, project, number, count }: { org: string; project: string; number: number; count: number }) {
  const [progress, setProgress] = useState<Download['progress']>(null)
  const download = useDownload(org, project, number, (d) => setProgress(d.progress ?? null))
  // A share of the files, in a label as wide as its widest, so the button never changes size (sc-11140).
  const preparing = progress?.total ? `Preparing… ${Math.floor((100 * progress.files) / progress.total)}%` : 'Preparing…'
  return (
    <Tooltip
      content={`Download the baseline, new and diff images of the ${plural(count, 'changed snapshot')}, with a manifest.json, as one .tar.zst file.`}
    >
      <Button
        size="sm"
        variant="ghost"
        disabled={download.isPending}
        aria-busy={download.isPending}
        onClick={() => {
          setProgress(null)
          download.mutate(undefined, {
            onSuccess: (d) => {
              if (d.url) window.location.assign(d.url)
            },
            // A toast, so the button stays where it is.
            onError: toastFailed,
          })
        }}
      >
        <span className="icon-slot">{download.isPending ? <Spinner small /> : <DownloadSimpleIcon size={14} weight="bold" />}</span>
        <SteadyLabel text={download.isPending ? preparing : 'Download images'} reserve={['Download images', 'Preparing… 100%']} />
      </Button>
    </Tooltip>
  )
}

/** A row's ✓ while a review note is open on the branch (sc-11779). */
const HELD = 'The review note above holds approvals: resolve it first, or use Resolve and approve.'

const actionLabel: Record<string, string> = { approve: 'Approved', reject: 'Rejected', variant: 'Also accepted this version', ignore: 'Ignored changes in these areas' }

/** Who reviewed the build: "Approved · visualci dogfood (agent) via @ada · 2 hours ago". */
function Reviews({ reviews }: { reviews: BuildReview[] }) {
  return (
    <section className="snap-group">
      <h2 className="group-title">Reviews</h2>
      <ul className="build-reviews">
        {reviews.map((r, i) => (
          <li key={i}>
            <strong>{actionLabel[r.action] ?? r.action}</strong>
            <span className="muted">by {r.by}</span>
            <span className="muted">
              <Ago at={r.created_at} />
            </span>
            {r.note && <q className="review-note">{r.note}</q>}
          </li>
        ))}
      </ul>
    </section>
  )
}

/** The build's branch, pull request and commit (with their pages on the forge, from the build's own read), and its base. */
function BuildMeta({ org, project, build }: { org: string; project: string; build: BuildDetail }) {
  const forge = build.forge
  const words = changeRequestWords(forge?.label)
  return (
    <div className="build-meta">
      <span className="meta-item">
        <GitBranchIcon size={15} aria-hidden />
        <BranchName branch={build.branch} queuedPr={build.queued_pr} fallback="unknown branch" />
      </span>
      {build.pr_number != null && (
        <span className="meta-item">
          <GitPullRequestIcon size={15} aria-hidden />
          <Tooltip content={`Everything this ${words.one} changes, across all its builds.`}>
            <Link to="/$org/$project/pulls/$number" params={{ org, project, number: build.pr_number }} className="mono">
              #{build.pr_number}
            </Link>
          </Tooltip>
          {forge?.pr_url && (
            <a href={forge.pr_url} target="_blank" rel="noreferrer" className="muted">
              on {forge.label}
            </a>
          )}
        </span>
      )}
      <span className="meta-item">
        <GitCommitIcon size={15} aria-hidden />
        {forge?.commit_url ? (
          <a href={forge.commit_url} target="_blank" rel="noreferrer" className="mono">
            {shortSha(build.commit_sha)}
          </a>
        ) : (
          <span className="mono" title={build.commit_sha}>
            {shortSha(build.commit_sha)}
          </span>
        )}
      </span>
      <span className="meta-item">
        <ArrowBendDownRightIcon size={15} aria-hidden />
        {build.base_build_number != null ? (
          <span>
            compared with{' '}
            <Link
              to="/$org/$project/builds/$number"
              params={{ org, project, number: build.base_build_number }}
              className="mono"
            >
              #{build.base_build_number}
            </Link>
          </span>
        ) : (
          <span className="muted">no base build</span>
        )}
      </span>
      <span className="meta-item muted">
        {build.mode === 'local' && <Pill tone="accent">Local</Pill>}{' '}
        <Hint content={environmentTitle(build)}>{environmentLabel(build.environment)}</Hint>
        {build.environment_info?.dirty ? ' · uncommitted changes' : ''}
        {build.mode === 'local' && (
          <Help>
            Approving sets the baseline on {build.branch}: screenshots for {environmentLabel(build.environment)} runs,
            PDFs and text for every run.
          </Help>
        )}
      </span>
      <span className="meta-item muted">
        <Ago at={build.created_at} />
      </span>
      <span className="meta-item muted">
        {build.ci_mode} mode{build.config && ', from visualci.yml'}
      </span>
      {build.config && (
        <details className="build-config">
          <summary>visualci.yml</summary>
          <CodeBlock code={JSON.stringify(build.config, null, 2)} label="visualci.yml, as sent with this build" />
        </details>
      )}
    </div>
  )
}

/** Where the build ran, for a tooltip: the CI job, or the user and machine. */
function environmentTitle(build: BuildDetail) {
  const info = build.environment_info ?? {}
  if (build.environment === 'ci') return info.job_url ? `Sent by the CI job ${info.job_url}` : 'Sent by a CI job.'
  const who = [info.user, info.machine].filter(Boolean).join(' on ')
  return who ? `Sent by ${who}, environment ${build.environment}.` : `Sent from the ${build.environment} environment.`
}
