import { useState, type ReactNode } from 'react'
import { Link, getRouteApi } from '@tanstack/react-router'
import { useSnapshotHistory, type HistoryDecided, type HistoryStep, type SnapshotHistory } from '../api/history'
import { QueryState } from '../components/QueryState'
import { PresignedImg, useExpiredRefetch } from '../components/PresignedImg'
import { BranchName } from '../components/BranchName'
import { Empty, Help, Pill, ReviewPill, Skeleton, StatePill } from '../components/ui'
import { timeAgo } from '../lib/format'

const route = getRouteApi('/_app/$org/$project/builds/$number/snapshots/$id/history')

/**
 * A snapshot's history (sc-12364): each CI build of its suite that added, changed or removed it, newest first, with
 * who decided it and its image then. Builds that left it unchanged aren't steps.
 */
export function HistoryPage() {
  const { org, project, number, id } = route.useParams()
  const q = useSnapshotHistory(org, project, number, id)
  const onExpired = useExpiredRefetch(q.refetch)
  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} skeleton={<Skeleton lines={6} height={72} />} />
  return <History org={org} project={project} number={number} id={id} history={q.data} onExpired={onExpired} />
}

/** The page's content, for the history it read. */
export function History({
  org,
  project,
  number,
  id,
  history,
  onExpired,
}: {
  org: string
  project: string
  number: number
  id: string
  history: SnapshotHistory
  onExpired: () => void
}) {
  const { snapshot, steps, more } = history
  return (
    <div className="page history">
      <div className="page-head">
        <div>
          <h1>
            History{' '}
            <Help label="About this page">
              Each build that added, changed or removed this snapshot, newest first, with who approved or rejected it and
              its image then. Builds that left it unchanged aren&rsquo;t listed.
            </Help>
          </h1>
          <p className="muted">
            <Link to="/$org/$project/builds/$number/snapshots/$id" params={{ org, project, number, id }} className="mono">
              {snapshot.name}
            </Link>
            {snapshot.platform && <span className="mono"> · {snapshot.platform}</span>}
          </p>
        </div>
      </div>
      {steps.length === 0 ? (
        <Empty title="No changes yet">A build that adds, changes or removes this snapshot shows here.</Empty>
      ) : (
        <ol className="history-steps">
          {steps.map((s) => (
            <Step key={s.snapshot} org={org} project={project} step={s} current={s.build === number} text={snapshot.kind === 'text'} onExpired={onExpired} />
          ))}
        </ol>
      )}
      {more && <p className="muted history-more">Only the newest {steps.length} builds are listed.</p>}
    </div>
  )
}

function Step({
  org,
  project,
  step: s,
  current,
  text,
  onExpired,
}: {
  org: string
  project: string
  step: HistoryStep
  current: boolean
  text: boolean
  onExpired: () => void
}) {
  const to = { to: '/$org/$project/builds/$number/snapshots/$id', params: { org, project, number: s.build, id: s.snapshot } } as const
  return (
    <li className="history-step" data-current={current || undefined}>
      {!text && (
        <Link {...to} className="history-image" aria-label={`Build #${s.build}'s image`}>
          <StepImage step={s} onExpired={onExpired} />
        </Link>
      )}
      <div className="history-facts">
        <div className="history-title">
          <Link {...to}>Build #{s.build}</Link>
          <StatePill state={s.state} />
          {current && <Pill tone="info">this build</Pill>}
        </div>
        <dl>
          <dt>Branch</dt>
          <dd>
            <BranchName branch={s.branch} />
            {s.pr_number != null && <span className="muted"> #{s.pr_number}</span>}
            <span className="mono muted"> {s.commit.slice(0, 7)}</span>
          </dd>
          <Decision step={s} />
          <dt>When</dt>
          <dd title={new Date(s.created_at).toLocaleString()}>{timeAgo(s.created_at)}</dd>
        </dl>
      </div>
    </li>
  )
}

/** The image at this step, at its own aspect, in its average colour until it loads. */
function StepImage({ step: s, onExpired }: { step: HistoryStep; onExpired: () => void }) {
  const [loaded, setLoaded] = useState(false)
  const img = s.image
  if (!img) {
    return (
      <span className="history-missing muted">
        Image deleted <Help label="Why was this deleted?">Images are kept for 90 days, apart from current baselines.</Help>
      </span>
    )
  }
  const ratio = img.width && img.height ? `${img.width} / ${img.height}` : undefined
  return (
    <span className="history-shot" style={{ aspectRatio: ratio, backgroundColor: loaded ? undefined : (img.color ?? undefined) }}>
      <PresignedImg src={img.url} alt="" loading="lazy" onExpired={onExpired} onLoad={() => setLoaded(true)} />
    </span>
  )
}

/** Who approved or rejected the step, or how its approval came without a review. */
function Decision({ step: s }: { step: HistoryStep }) {
  const d = s.decided
  if (!d) {
    // Nobody decided it in this build: what became of the build (waiting, superseded, its PR closed)
    return (
      <Fact label="Review">
        <ReviewPill review={s.review ?? s.build_review} />
      </Fact>
    )
  }
  return decisionFact(d)
}

function decisionFact(d: HistoryDecided) {
  switch (d.kind) {
    case 'review':
      return <Fact label={d.action === 'approve' ? 'Approved by' : 'Rejected by'}>{d.by ?? 'Someone'}</Fact>
    case 'carried':
      return (
        <Fact label="Approved">
          Carried over <Help label="What does carried over mean?">An earlier build of the branch approved the same change.</Help>
        </Fact>
      )
    case 'inherited':
      return (
        <Fact label="Approved">
          {d.build != null ? `On build #${d.build}` : 'On the base branch'}{' '}
          <Help label="Approved on another build?">The base branch&rsquo;s build approved this change.</Help>
        </Fact>
      )
    case 'rejection_carried':
      return (
        <Fact label="Rejected">
          {d.build != null ? `On build #${d.build}` : 'On an earlier build'}{' '}
          <Help label="Rejected on another build?">An earlier build of this branch rejected the same change.</Help>
        </Fact>
      )
    case 'automatic':
      return (
        <Fact label="Approved">
          Automatically <Help label="Why automatically?">A default branch&rsquo;s first build is approved without a review.</Help>
        </Fact>
      )
  }
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </>
  )
}
