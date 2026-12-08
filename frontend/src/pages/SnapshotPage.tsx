import { createContext, useCallback, useContext, useEffect, useId, useMemo, useRef, useState, type CSSProperties, type ReactNode, type SyntheticEvent } from 'react'
import { Link, getRouteApi, useNavigate } from '@tanstack/react-router'
import {
  ArrowLeftIcon,
  CaretDownIcon,
  CaretLeftIcon,
  CaretRightIcon,
  CheckIcon,
  KeyboardIcon,
  XIcon,
} from '@phosphor-icons/react'
import { useBuild } from '../api/build'
import { usePageAction, useReview, useSnapshot } from '../api/hooks'
import type { AppliedIgnoreRule, BuildDetail, MovedLine, PageRow, SnapshotData, SnapshotRow, SnapshotState, TextLine } from '../api/types'
import { errorMessage } from '../api/client'
import { CommentButton, CommentHint, CommentsProvider, PageThreads, Pins } from '../components/Comments'
import { QueryState } from '../components/QueryState'
import { PresignedImg, useExpiredRefetch } from '../components/PresignedImg'
import { Button, Help, Kbd, Pill, ReviewPill, StatePill, type Tone } from '../components/ui'
import { Hint, Tooltip } from '../components/Tooltip'
import { ReviewNoteButton, ReviewNoteField, useReviewNote } from '../components/ReviewNote'
import { n, percent, plural } from '../lib/format'
import { usePersistentState } from '../lib/theme'
import { ShortcutHelp } from '../components/ShortcutHelp'
import { approvedElsewhereLabel, compareForReview, reviewable, useReviewOrder, type ReviewOrder } from './BuildPage'
import { TextSnapshot, textHunks } from '../components/TextSnapshot'
import { SliderStage } from '../components/SliderStage'
import { MaskedAreas } from '../components/MaskedAreas'
import { RenderWarning } from '../components/RenderWarning'
import { opLabel, pageTone, shownOp } from '../lib/pageLabels'
import { SNAPSHOT_MODES, type SnapshotMode, showsViewer } from '../lib/snapshotModes'
import { ZOOMS, ZoomContext, captureScale, shotWidth, useZoomClick, zoomLabel, type Zoom } from '../lib/zoom'

const route = getRouteApi('/_app/$org/$project/builds/$number/snapshots/$id')

const MODES = SNAPSHOT_MODES
type Mode = SnapshotMode
const modeLabel: Record<Mode, string> = {
  side: 'Side by side',
  diff: 'Diff',
  slider: 'Slider',
  base: 'Baseline',
  head: 'This build',
}
const modeHint: Record<Mode, string> = {
  side: 'The baseline and this build next to each other, with the changes marked on both.',
  diff: 'One image with the changed pixels marked in colour.',
  slider: 'This build over the baseline: drag the divider to wipe between them.',
  base: 'The approved baseline on its own.',
  head: "This build's image on its own.",
}
const zoomHint: Record<Zoom, string> = {
  fit: 'Fit the images to the screen.',
  '100': 'Show the images at their own size.',
  '200': 'Show the images at twice their size.',
}

const VARIANT_HINT =
  'Count this image as correct too. The approved image stays the baseline, and from now on a build that draws this ' +
  'page like this one passes as well, on every branch. Use it when a page renders two right ways, such as fonts ' +
  'hinted differently on two CI runners.'
const IGNORE_HINT =
  'Stop counting this exact difference as a change, in this build and every later one. Any other change to the ' +
  'page still needs review. Use it for a known, harmless difference you never want to review again.'

/** How changed regions are marked on a page's images: filled boxes, rings around them, everything else dimmed, or
 *  nothing. */
const HIGHLIGHTS = ['boxes', 'outline', 'dim', 'off'] as const
type Highlight = (typeof HIGHLIGHTS)[number]
const highlightLabel: Record<Highlight, string> = { boxes: 'Boxes', outline: 'Outline', dim: 'Dim the rest', off: 'Off' }

const stateRank: Record<SnapshotState, number> = {
  changed: 0,
  added: 1,
  removed: 2,
  failed: 3,
  pending: 4,
  ignored: 5,
  unchanged: 6,
}

/** The same order as the build page: by state group, then the largest change first (or by name). */
function orderSnapshots(list: SnapshotRow[], order: ReviewOrder) {
  const within = compareForReview(order)
  return [...list].sort((a, b) => stateRank[a.state] - stateRank[b.state] || within(a, b))
}

const isTyping = (t: EventTarget | null) =>
  t instanceof HTMLElement && (t.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(t.tagName))

export function SnapshotPage() {
  // What sticks below the review bar (the page list, the shortcut help) sits under it however many rows it wraps to.
  const observer = useRef<ResizeObserver | null>(null)
  const reviewBar = useCallback((bar: HTMLDivElement | null) => {
    const root = document.documentElement
    observer.current?.disconnect()
    if (!bar) {
      root.style.removeProperty('--review-bar-h')
      return
    }
    const set = () => root.style.setProperty('--review-bar-h', `${bar.offsetHeight}px`)
    set()
    if (typeof ResizeObserver !== 'undefined') {
      observer.current = new ResizeObserver(set)
      observer.current.observe(bar)
    }
  }, [])
  const { org, project, number, id } = route.useParams()
  const navigate = useNavigate()
  const [fullText, setFullText] = useState(false)
  const search = route.useSearch()
  const wantPrevious = search.against === 'previous'
  const q = useSnapshot(org, project, number, id, fullText, wantPrevious)
  // "Compared with: Previous build" changes only what's shown: review, the check and credits use the baseline.
  const setAgainst = useCallback(
    (previous: boolean, thread?: string) =>
      navigate({
        to: '.',
        search: (s: Record<string, unknown>) => ({
          ...s,
          against: previous ? ('previous' as const) : undefined,
          thread: thread ?? (s.thread as string | undefined),
        }),
        replace: true,
      }),
    [navigate],
  )
  const buildQ = useBuild(org, project, number)
  const review = useReview(org, project, number)
  const pageAction = usePageAction(org, project, number)
  const onExpired = useExpiredRefetch(q.refetch)

  const [mode, setMode] = usePersistentState<Mode>('vci-view-mode', 'side', MODES)
  const linkedMode = search.mode
  useEffect(() => {
    if (linkedMode) setMode(linkedMode)
  }, [linkedMode, setMode])
  const [highlight, setHighlight] = usePersistentState<Highlight>('vci-highlight', 'boxes', HIGHLIGHTS)
  // Every image on the page shares one zoom; each snapshot opens fitted to the screen.
  const [zoom, setZoom] = useState<Zoom>('fit')
  const zoomValue = useMemo(() => ({ zoom, setZoom }), [zoom])
  // `h` turns the highlight off and back on to the style it had.
  const lastHighlight = useRef<Highlight>(highlight === 'off' ? 'boxes' : highlight)
  useEffect(() => {
    if (highlight !== 'off') lastHighlight.current = highlight
  }, [highlight])
  const [active, setActive] = useState(0)
  const [help, setHelp] = useState(false)
  const pageRefs = useRef<(HTMLElement | null)[]>([])

  const build = buildQ.data?.build
  const [order] = useReviewOrder()
  const ordered = useMemo(() => orderSnapshots(buildQ.data?.snapshots ?? [], order), [buildQ.data, order])
  const current = ordered.find((s) => s.id === id)
  // Step through the snapshots that need attention; within unchanged ones, through those.
  const siblings = useMemo(
    () => ordered.filter((s) => (current?.state === 'unchanged') === (s.state === 'unchanged')),
    [ordered, current],
  )
  const at = siblings.findIndex((s) => s.id === id)
  const prev = at > 0 ? siblings[at - 1] : undefined
  const next = at >= 0 && at < siblings.length - 1 ? siblings[at + 1] : undefined
  const nextToReview =
    build && siblings.slice(at + 1).find((s) => reviewable(build, s) && s.review == null)

  const pages = q.data?.pages ?? []
  // A screenshot or image is one picture: pages are only a PDF's.
  const isImage = q.data?.snapshot.kind === 'image'
  const canReview = !!(build && q.data && q.data.can_review !== false && !q.data.review_refused && reviewable(build, q.data.snapshot))
  // Text snapshots have no pages to step through: j and k move between the diff's changes instead.
  const isText = q.data?.snapshot.kind === 'text' && !!q.data.text
  const text = useMemo(
    () => (isText && q.data ? textHunks(q.data.pages[0]?.text_diff ?? [], q.data.text!.head_lines) : null),
    [isText, q.data],
  )
  const stops = text ? text.hunks.length : pages.length
  const viewer = showsViewer(isText, pages.length)

  const goTo = useCallback((i: number) => {
    const el = pageRefs.current[i]
    if (!el) return
    setActive(i)
    el.scrollIntoView({ block: 'start', behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' })
  }, [])

  // The review's note (sc-8799): sent with approve or reject, then cleared.
  const note = useReviewNote()
  const doReview = useCallback(
    (action: 'approve' | 'reject') => {
      review.mutate(
        { action, snapshot_ids: [id], note: note.value },
        {
          onSuccess: () => {
            note.clear()
            if (action === 'approve' && nextToReview) {
              navigate({
                to: '/$org/$project/builds/$number/snapshots/$id',
                params: { org, project, number, id: nextToReview.id },
              })
            }
          },
        },
      )
    },
    [review, id, nextToReview, navigate, org, project, number, note],
  )

  // Reset the page cursor when moving to another snapshot.
  useEffect(() => {
    setActive(0)
    setFullText(false)
    window.scrollTo({ top: 0 })
  }, [id])

  // Track the page in view so j/k continue from where the reader scrolled to.
  useEffect(() => {
    const els = pageRefs.current.slice(0, stops).filter((e): e is HTMLElement => !!e)
    if (!els.length) return
    const io = new IntersectionObserver(
      (entries) => {
        const visible = entries.filter((e) => e.isIntersecting)
        if (!visible.length) return
        const top = visible.reduce((a, b) => (a.boundingClientRect.top < b.boundingClientRect.top ? a : b))
        const i = Number((top.target as HTMLElement).dataset.index)
        if (!Number.isNaN(i)) setActive(i)
      },
      { rootMargin: '-120px 0px -60% 0px' },
    )
    els.forEach((e) => io.observe(e))
    return () => io.disconnect()
  }, [stops, id, fullText])

  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.metaKey || e.ctrlKey || e.altKey || isTyping(e.target)) return
      switch (e.key) {
        case 'j':
          goTo(Math.min(active + 1, stops - 1))
          break
        case 'k':
          goTo(Math.max(active - 1, 0))
          break
        case '4':
        case '5':
        case '1':
        case '2':
        case '3':
          if (isText) return
          setMode(MODES[Number(e.key) - 1])
          break
        case 'z':
          if (isText) return
          setZoom((z) => ZOOMS[(ZOOMS.indexOf(z) + 1) % ZOOMS.length])
          break
        case 'h':
          if (isText) return
          setHighlight((h) => (h === 'off' ? lastHighlight.current : 'off'))
          break
        case 'a':
          if (canReview && !review.isPending) doReview('approve')
          break
        case 'r':
          if (canReview && !review.isPending) doReview('reject')
          break
        case ']':
          if (next) navigate({ to: '/$org/$project/builds/$number/snapshots/$id', params: { org, project, number, id: next.id } })
          break
        case '[':
          if (prev) navigate({ to: '/$org/$project/builds/$number/snapshots/$id', params: { org, project, number, id: prev.id } })
          break
        case '?':
          setHelp((h) => !h)
          break
        case 'Escape':
          setHelp(false)
          break
        default:
          return
      }
      e.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [active, stops, isText, goTo, setMode, canReview, review.isPending, doReview, next, prev, navigate, org, project, number])

  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const { snapshot, moved_lines } = q.data
  const changedPages = pages.filter((p) => shownOp(p) !== 'unchanged').length
  // Pages let through by `max_changed`: shown, with the pixels they changed, never hidden.
  const tolerated = pages.filter((p) => p.state === 'within_tolerance')
  const toleratedPixels = tolerated.reduce((sum, p) => sum + (p.diff?.changed_pixels ?? 0), 0)
  const previous = q.data.previous ?? null
  const comparedPrevious = q.data.against === 'previous' && previous
  const switching = q.isPlaceholderData || (wantPrevious !== (q.data.against === 'previous') && !!previous && q.isFetching)

  return (
    <CommentsProvider
      org={org}
      project={project}
      build={number}
      snapshotId={id}
      threads={q.data.threads ?? []}
      compared={comparedPrevious ? { kind: 'previous', build: previous.build } : { kind: 'baseline' }}
      previousBuild={previous?.build ?? null}
      showPrevious={(thread) => setAgainst(true, thread)}
      initialThread={search.thread}
      canComment={q.data.can_review !== false}
      canResolve={q.data.can_review !== false}
    >
    <OldSide.Provider value={comparedPrevious ? `Build #${previous.build}` : 'Baseline'}>
    <ZoomContext.Provider value={zoomValue}>
    <div className="review">
      <div className="review-bar" ref={reviewBar}>
        <div className="review-bar-id">
          <Tooltip content={`Back to build #${number}`} side="bottom">
            <Link to="/$org/$project/builds/$number" params={{ org, project, number }} className="icon-btn" aria-label={`Back to build #${number}`}>
              <ArrowLeftIcon size={16} />
            </Link>
          </Tooltip>
          <div className="review-title">
            <h1 className="mono">{snapshot.name}</h1>
            <div className="review-sub">
              {/* Within tolerance says more than "unchanged", and the two side by side read as a contradiction. */}
              {tolerated.length === 0 && <StatePill state={snapshot.state} />}
              {tolerated.length > 0 && (
                <Pill tone="info" title="Changed pixels, within the project's or visualci.yml's max_changed">
                  within tolerance · {n(toleratedPixels)} px
                </Pill>
              )}
              <ReviewPill review={snapshot.review} />
              {snapshot.platform && <span className="mono muted">{snapshot.platform}</span>}
              {!isText && pages.length > 0 && (
                <span className="muted">
                  {changedPages > 0 ? `${changedPages} of ${plural(pages.length, 'page')} differ` : plural(pages.length, 'page')}
                </span>
              )}
              {previous && (
                <span className="compared-with">
                  <span className="muted" id="compared-with">
                    Compared with
                  </span>
                  <span className="seg seg-sm" role="radiogroup" aria-labelledby="compared-with">
                    <Tooltip content="Compare with the approved baseline. Review, the pull request check and credits always use it.">
                      <button type="button" role="radio" aria-checked={!wantPrevious} className="seg-btn" onClick={() => setAgainst(false)}>
                        Baseline
                      </button>
                    </Tooltip>
                    <Tooltip
                      content={`Compare with build #${previous.build}, this snapshot's previous build on the branch, to check a fix against a comment. Approving still compares with the baseline.`}
                    >
                      <button type="button" role="radio" aria-checked={wantPrevious} className="seg-btn" onClick={() => setAgainst(true)}>
                        Previous build <span className="muted mono">#{previous.build}</span>
                      </button>
                    </Tooltip>
                  </span>
                  {switching && <span className="muted">Comparing…</span>}
                </span>
              )}
            </div>
          </div>
        </div>

        {viewer && (
        <div className="seg" role="radiogroup" aria-label="View mode">
          {MODES.map((m, i) => (
            <Tooltip key={m} content={modeHint[m]} side="bottom">
              <button type="button" role="radio" aria-checked={mode === m} className="seg-btn" onClick={() => setMode(m)}>
                {modeLabel[m]}
                <Kbd>{i + 1}</Kbd>
              </button>
            </Tooltip>
          ))}
        </div>
        )}

        {viewer && (
          <div className="seg seg-sm zoom-pick" role="radiogroup" aria-label="Zoom">
            {ZOOMS.map((z) => (
              <Tooltip key={z} content={<>{zoomHint[z]} <Kbd>z</Kbd> cycles through the zooms.</>} side="bottom">
                <button type="button" role="radio" aria-checked={zoom === z} className="seg-btn" onClick={() => setZoom(z)}>
                  {zoomLabel[z]}
                </button>
              </Tooltip>
            ))}
          </div>
        )}

        <div className="review-bar-end">
          {!isText && pages.length > 0 && <CommentButton page={pages[Math.max(0, active)]?.position ?? 0} />}
          {viewer && (
            <label className="highlight-pick">
              <span>Highlight</span>
              <Tooltip content={<>How the changed regions are marked on the images. <Kbd>h</Kbd> turns the marks off and on.</>}>
                <select className="input input-sm" value={highlight} onChange={(e) => setHighlight(e.target.value as Highlight)}>
                  {HIGHLIGHTS.map((h) => (
                    <option key={h} value={h}>
                      {highlightLabel[h]}
                    </option>
                  ))}
                </select>
              </Tooltip>
            </label>
          )}
          <span className="pager">
            <SiblingLink org={org} project={project} number={number} s={prev} dir="prev" />
            <span className="mono muted pager-pos">
              {at >= 0 ? `${at + 1}/${siblings.length}` : ''}
            </span>
            <SiblingLink org={org} project={project} number={number} s={next} dir="next" />
          </span>
          <Tooltip content={<>Keyboard shortcuts <Kbd>?</Kbd></>}>
            <button type="button" className="icon-btn hide-sm" onClick={() => setHelp((h) => !h)} aria-label="Keyboard shortcuts">
              <KeyboardIcon size={17} />
            </button>
          </Tooltip>
          {canReview && (
            <>
              <ReviewNoteButton note={note} />
              <Tooltip content={<>This change is a mistake: the build fails its check until a new build fixes it. <Kbd>r</Kbd></>}>
                <Button
                  variant="danger"
                  size="sm"
                  aria-pressed={snapshot.review === 'rejected'}
                  loading={review.isPending && review.variables?.action === 'reject'}
                  onClick={() => doReview('reject')}
                >
                  <XIcon size={14} weight="bold" /> Reject
                </Button>
              </Tooltip>
              <Tooltip content={<>This change is intended: the new image becomes the baseline later builds on this branch compare with. <Kbd>a</Kbd></>}>
                <Button
                  variant="approve"
                  size="sm"
                  aria-pressed={snapshot.review === 'approved'}
                  loading={review.isPending && review.variables?.action === 'approve'}
                  onClick={() => doReview('approve')}
                >
                  <CheckIcon size={14} weight="bold" /> {snapshot.review === 'approved' ? 'Approved' : 'Approve'}
                </Button>
              </Tooltip>
            </>
          )}
        </div>
        {canReview && <ReviewNoteField note={note} />}
        {q.data.review_refused && build && reviewable(build, snapshot) && <p className="muted review-refused">{q.data.review_refused}</p>}
      </div>

      {help && <ShortcutHelp onClose={() => setHelp(false)} canReview={canReview} isText={isText} />}

      {current?.approved_elsewhere && (
        <p className="notice review-notice">
          <CheckIcon size={15} weight="bold" aria-hidden />
          <span>
            {approvedElsewhereLabel(current.approved_elsewhere)}: this exact version.{' '}
            <Link
              to="/$org/$project/builds/$number/snapshots/$id"
              params={{ org, project, number: current.approved_elsewhere.build, id: current.approved_elsewhere.snapshot_id }}
            >
              See it in build #{current.approved_elsewhere.build}
            </Link>
          </span>
        </p>
      )}

      {(review.isError || pageAction.isError) && (
        <p className="notice review-notice" data-tone="removed">
          {errorMessage(review.error ?? pageAction.error)}
        </p>
      )}

      {text && q.data ? (
        <div className="review-body review-body-text">
          {snapshot.error && (
            <p className="notice" data-tone="removed">
              <strong>Couldn’t process this snapshot:</strong> {snapshot.error}
            </p>
          )}
          <TextSnapshot
            data={q.data}
            hunks={text.hunks}
            trailing={text.trailing}
            full={fullText}
            loadingFull={q.isFetching && q.isPlaceholderData}
            onToggleFull={() => setFullText((f) => !f)}
            active={active}
            hunkRef={(i, el) => {
              pageRefs.current[i] = el
            }}
          />
          {snapshot.ignore_rules && snapshot.ignore_rules.length > 0 && (
            <AppliedRules rules={snapshot.ignore_rules} />
          )}
        </div>
      ) : (
      <div className="review-body" data-single={isImage || undefined}>
        {!isImage && (
        <aside className="page-rail" aria-label="Pages">
          <ol>
            {pages.map((p, i) => (
              <li key={p.position}>
                <button
                  type="button"
                  className="rail-item"
                  data-op={shownOp(p)}
                  data-active={i === active || undefined}
                  onClick={() => goTo(i)}
                >
                  <span className="mono">{pageLabel(p)}</span>
                  <span className="rail-op">{opLabel(p)}</span>
                </button>
              </li>
            ))}
          </ol>
          {pages.length > 1 && (
            <p className="rail-hint muted">
              <Kbd>j</Kbd> <Kbd>k</Kbd> to move
            </p>
          )}
        </aside>
        )}

        <div className="pages">
          {snapshot.error && (
            <p className="notice" data-tone="removed">
              <strong>Couldn’t process this snapshot:</strong> {snapshot.error}
            </p>
          )}
          {snapshot.warning && <RenderWarning warning={snapshot.warning} changes={snapshot.structure_changes} />}
          {moved_lines.length > 0 && <MovedLines lines={moved_lines} />}
          <PageThreads page={null} />
          {pages.length === 0 && !snapshot.error && !snapshot.warning && (
            <div className="empty">
              <h3>Rendering</h3>
            </div>
          )}
          {pages.map((p, i) => (
            <PageView
              key={`${id}-${p.position}`}
              ref={(el) => {
                pageRefs.current[i] = el
              }}
              index={i}
              page={p}
              mode={mode}
              highlight={highlight}
              active={i === active}
              collapsedByDefault={shownOp(p) === 'unchanged' && changedPages > 0}
              snapshot={q.data!}
              build={build}
              onExpired={onExpired}
              action={pageAction}
            />
          ))}
        </div>
      </div>
      )}
    </div>
    </ZoomContext.Provider>
    </OldSide.Provider>
    </CommentsProvider>
  )
}

function SiblingLink({
  org,
  project,
  number,
  s,
  dir,
}: {
  org: string
  project: string
  number: number
  s: SnapshotRow | undefined
  dir: 'prev' | 'next'
}) {
  const Icon = dir === 'prev' ? CaretLeftIcon : CaretRightIcon
  const label = dir === 'prev' ? 'Previous snapshot ([)' : 'Next snapshot (])'
  if (!s) {
    return (
      <span className="icon-btn" aria-disabled="true" aria-label={label}>
        <Icon size={16} />
      </span>
    )
  }
  return (
    <Tooltip content={`${label}: ${s.name}`} side="bottom">
      <Link to="/$org/$project/builds/$number/snapshots/$id" params={{ org, project, number, id: s.id }} className="icon-btn" aria-label={`${label}: ${s.name}`}>
        <Icon size={16} />
      </Link>
    </Tooltip>
  )
}

function MovedLines({ lines }: { lines: MovedLine[] }) {
  const [all, setAll] = useState(false)
  const shown = all ? lines : lines.slice(0, 8)
  return (
    <section className="moved">
      <h2>
        Moved to another page <span className="muted mono">{lines.length}</span>
      </h2>
      <ul>
        {shown.map((l, i) => (
          <li key={i}>
            <span className="moved-text">{l.text}</span>
            <span className="mono moved-pages">
              page {l.from_page + 1} → page {l.to_page + 1}
            </span>
          </li>
        ))}
      </ul>
      {lines.length > shown.length && (
        <Button size="sm" variant="ghost" onClick={() => setAll(true)}>
          Show all {lines.length}
        </Button>
      )}
    </section>
  )
}

function pageLabel(p: PageRow) {
  if (p.op === 'inserted') return `p${(p.head_index ?? 0) + 1}`
  if (p.op === 'removed') return `p${(p.base_index ?? 0) + 1}`
  const h = (p.head_index ?? 0) + 1
  const b = (p.base_index ?? 0) + 1
  return h === b ? `p${h}` : `p${b}→${h}`
}

/** " page 3" for a PDF's page, nothing for an image (alt text and labels read "name, base"). */
function pageWords(p: PageRow, kind: string) {
  return kind === 'image' ? '' : ` ${pageTitle(p).toLowerCase()}`
}

function pageTitle(p: PageRow) {
  const b = p.base_index != null ? p.base_index + 1 : null
  const h = p.head_index != null ? p.head_index + 1 : null
  if (p.op === 'inserted') return `Page ${h}`
  if (p.op === 'removed') return `Page ${b}`
  return b === h ? `Page ${h}` : `Page ${b} → ${h}`
}

type PageViewProps = {
  index: number
  page: PageRow
  mode: Mode
  highlight: Highlight
  active: boolean
  collapsedByDefault: boolean
  snapshot: SnapshotData
  build: BuildDetail | undefined
  onExpired: () => void
  action: ReturnType<typeof usePageAction>
  ref: (el: HTMLElement | null) => void
}

function PageView({ index, page: p, mode, highlight, active, collapsedByDefault, snapshot, build, onExpired, action, ref }: PageViewProps) {
  const [open, setOpen] = useState(!collapsedByDefault)
  // A page that draws the same pixels shows as unchanged: one image, no diff views
  const shown = useMemo(() => ({ ...p, op: shownOp(p) }), [p])
  const d = p.diff
  const actionable = p.op === 'changed' && p.state === 'changed' && build?.mode === 'ci'
  const busy = (a: 'variant' | 'ignore') =>
    action.isPending && action.variables?.position === p.position && action.variables.action === a

  return (
    <article ref={ref} data-index={index} className="page-row" data-op={shownOp(p)} data-active={active || undefined}>
      <header className="page-row-head">
        <button type="button" className="page-row-title" onClick={() => setOpen((o) => !o)} aria-expanded={open}>
          <CaretDownIcon size={14} className="caret" data-open={open || undefined} aria-hidden />
          <strong>{snapshot.snapshot.kind === 'image' ? snapshot.snapshot.name : pageTitle(p)}</strong>
        </button>
        <Pill tone={pageTone(p)}>{opLabel(p)}</Pill>
        {d && (
          <span className="diff-stats mono muted">
            {d.size_changed ? (
              <span>
                size changed
                {p.base_size && p.head_size && ` ${p.base_size[0]}×${p.base_size[1]} → ${p.head_size[0]}×${p.head_size[1]}`}
              </span>
            ) : (
              <>
                <span>
                  {n(d.changed_pixels)} px ({percent(d.changed_fraction)})
                </span>
                {d.regions.length > 0 && <span>{plural(d.regions.length, 'region')}</span>}
                {d.anti_aliased_pixels > 0 && <span>{n(d.anti_aliased_pixels)} anti-aliased</span>}
                {d.masked.length > 0 && (
                  <Hint content="Ignore rules in visualci.yml or the project's settings leave the hatched areas out of the comparison.">
                    {d.masked_pixels > 0 ? `${n(d.masked_pixels)} px masked` : plural(d.masked.length, 'masked area')}
                  </Hint>
                )}
              </>
            )}
          </span>
        )}
        {snapshot.snapshot.kind !== 'text' && <CommentHint page={p.position} extra={hintFor(mode, shown)} />}
        {actionable && (
          <span className="page-actions">
            <Tooltip content={VARIANT_HINT}>
              <Button
                size="sm"
                variant="ghost"
                loading={busy('variant')}
                onClick={() => action.mutate({ snapshotId: snapshot.snapshot.id, position: p.position, action: 'variant' })}
              >
                Accept as variant
              </Button>
            </Tooltip>
            <Tooltip content={IGNORE_HINT}>
              <Button
                size="sm"
                variant="ghost"
                loading={busy('ignore')}
                onClick={() => action.mutate({ snapshotId: snapshot.snapshot.id, position: p.position, action: 'ignore' })}
              >
                Ignore this change
              </Button>
            </Tooltip>
          </span>
        )}
      </header>

      {open && (
        <>
          <PageImages page={shown} pdfChanged={p.op === 'changed'} mode={mode} highlight={highlight} onExpired={onExpired} name={snapshot.snapshot.name} kind={snapshot.snapshot.kind} />
          {p.text_diff.length > 0 && <TextDiff lines={p.text_diff} />}
        </>
      )}
      <PageThreads page={p.position} />
    </article>
  )
}

/** Where a comment goes in views that show more than one image. */
function hintFor(mode: Mode, p: PageRow): string | undefined {
  if (!p.base_url || !p.head_url || p.op === 'unchanged') return undefined
  if (mode === 'diff') return "It goes on this build's image."
  if (mode === 'slider') return 'It goes on the image where you press. Drag the divider by its handle, or use the arrow keys.'
  return undefined
}

/** What's drawn over a page's images: the hatched masked areas, and the changed regions in the chosen style. */
function Overlays({ page, style }: { page: PageRow; style: Highlight }) {
  if (style === 'off') return null
  return (
    <>
      <MaskedAreas diff={page.diff} />
      <Regions page={page} style={style} />
    </>
  )
}

function Regions({ page, style }: { page: PageRow; style: Highlight }) {
  const maskId = `dim${useId().replace(/[^A-Za-z0-9_-]/g, '')}`
  const d = page.diff
  if (style === 'off' || !d || d.size_changed || !d.regions.length || !d.width || !d.height) return null
  if (style === 'dim') {
    // A veil over the whole image with a hole for each region, a little larger than the region so its edges show.
    const pad = Math.max(4, Math.round(Math.max(d.width, d.height) * 0.004))
    const holes = d.regions.map((r) => ({
      x: r.x - pad,
      y: r.y - pad,
      width: r.width + 2 * pad,
      height: r.height + 2 * pad,
    }))
    return (
      <svg className="regions regions-dim" viewBox={`0 0 ${d.width} ${d.height}`} preserveAspectRatio="none" aria-hidden>
        <mask id={maskId}>
          <rect width={d.width} height={d.height} fill="white" />
          {holes.map((h, i) => (
            <rect key={i} {...h} fill="black" />
          ))}
        </mask>
        <rect className="dim-veil" width={d.width} height={d.height} mask={`url(#${maskId})`} />
        {holes.map((h, i) => (
          <rect key={i} className="dim-edge" {...h} vectorEffect="non-scaling-stroke" />
        ))}
      </svg>
    )
  }
  return (
    <span className={`regions regions-${style}`} aria-hidden>
      {d.regions.map((r, i) => (
        <span
          key={i}
          className="region"
          style={{
            left: `${(r.x / d.width) * 100}%`,
            top: `${(r.y / d.height) * 100}%`,
            width: `${(r.width / d.width) * 100}%`,
            height: `${(r.height / d.height) * 100}%`,
          }}
        />
      ))}
    </span>
  )
}

function Frame({ label, children, tone }: { label: string; children: ReactNode; tone?: Tone }) {
  return (
    <figure className="frame">
      {label && <figcaption><span className="frame-label" data-tone={tone}>{label}</span></figcaption>}
      {children}
    </figure>
  )
}

/** What the old side is called: the baseline ("Base"), or the previous build while comparing with it. */
const OldSide = createContext('Baseline')

function Missing({ text }: { text: string }) {
  return <div className="missing">{text}</div>
}

type Size = [number, number]

/** The larger of two sizes, in each direction: the canvas a diff or a slider draws both versions on. */
const canvasOf = (a?: Size | null, b?: Size | null): Size | undefined =>
  a && b ? [Math.max(a[0], b[0]), Math.max(a[1], b[1])] : (a ?? b ?? undefined)

/**
 * One image of a page at the page's zoom: never larger than its own size (its pixels over its capture scale), fitted
 * to the screen by default, and scrolling sideways in its column when zoomed past it. Click it to zoom in or out.
 * Until its size is known it shows at its own pixel size, at most the column's width.
 */
function Shot({
  size,
  scale,
  children,
  zoomable = true,
}: {
  size: Size | undefined
  scale: number
  children: ReactNode
  zoomable?: boolean
}) {
  const { zoom } = useContext(ZoomContext)
  const zoomClick = useZoomClick()
  const width = size ? shotWidth(size, scale, zoom) : undefined
  return (
    <div className="shot-scroll" data-zoom={zoom}>
      <span
        className="shot"
        data-sized={width ? true : undefined}
        data-zoomable={zoomable && width ? zoom : undefined}
        data-own-width={size ? size[0] / scale : undefined}
        style={width ? { width: zoom === 'fit' ? `min(100%, ${width})` : width } : undefined}
        onClick={zoomable && width ? zoomClick : undefined}
      >
        {children}
      </span>
    </div>
  )
}

/** The grid's columns for these images: each at most as wide as its image is shown, centred, so two phone screenshots
 *  sit side by side at about phone size instead of each filling half the page. */
function columns(widths: (string | undefined)[]): CSSProperties | undefined {
  if (widths.some((w) => !w)) return undefined
  return { '--cols': widths.map((w) => `minmax(0, ${w})`).join(' ') } as CSSProperties
}

/**
 * One side's comment pins over a diff or slider canvas: a layer the size of that side's image within the canvas, so a
 * pin is in that image's own pixels whichever view it's drawn in. `clip` hides the part past the slider's divider, and
 * presses there go to the other side's layer.
 */
function SidePins({ page, side, size, canvas, clip }: { page: number; side: 'base' | 'head'; size?: Size | null; canvas?: Size; clip?: string }) {
  if (!size || !canvas) return null
  return (
    <span
      className="pins-layer"
      data-side={side}
      style={{ width: `${(size[0] / canvas[0]) * 100}%`, height: `${(size[1] / canvas[1]) * 100}%`, clipPath: clip }}
    >
      <Pins page={page} side={side} size={size} />
    </span>
  )
}

export function PageImages({
  page: p,
  mode,
  highlight,
  onExpired,
  name,
  kind,
  pdfChanged = false,
}: {
  page: PageRow
  mode: Mode
  highlight: Highlight
  onExpired: () => void
  name: string
  kind: string
  pdfChanged?: boolean
}) {
  const old = useContext(OldSide)
  const { zoom } = useContext(ZoomContext)
  const scale = captureScale(name)
  // Sizes come from the server, else from the images once they load.
  const [loaded, setLoaded] = useState<{ base?: Size; head?: Size }>({})
  const note = (side: 'base' | 'head') => (e: SyntheticEvent<HTMLImageElement>) => {
    const img = e.currentTarget
    setLoaded((l) => (l[side] ? l : { ...l, [side]: [img.naturalWidth, img.naturalHeight] }))
  }
  const baseSize = p.base_size ?? loaded.base
  const headSize = p.head_size ?? loaded.head
  const width = (size?: Size) => (size ? shotWidth(size, scale, zoom) : undefined)

  if (p.expired) {
    return (
      <div className="frames frames-one">
        <Frame label={p.op === 'unchanged' ? 'Unchanged' : 'Changed'}>
          <div className="missing">
            Images deleted{' '}
            <Help label="Why were these deleted?">Images are kept for 90 days, apart from current baselines.</Help>
          </div>
        </Frame>
      </div>
    )
  }
  const base = p.base_url ? (
    <Shot size={baseSize} scale={scale}>
      <PresignedImg src={p.base_url} draggable={false} alt={`${name}, ${old.toLowerCase()}${pageWords(p, kind)}`} loading="lazy" onExpired={onExpired} onLoad={note('base')} />
      <Overlays page={p} style={highlight} />
      <Pins page={p.position} side="base" size={p.base_size} />
    </Shot>
  ) : (
    <Missing text={kind === 'image' ? 'Not in the base build.' : 'No page here in the base build: this page was inserted.'} />
  )
  const head = p.head_url ? (
    <Shot size={headSize} scale={scale}>
      <PresignedImg src={p.head_url} draggable={false} alt={`${name}, this build${pageWords(p, kind)}`} loading="lazy" onExpired={onExpired} onLoad={note('head')} />
      <Overlays page={p} style={highlight} />
      <Pins page={p.position} side="head" size={p.head_size} />
    </Shot>
  ) : (
    <Missing text={kind === 'image' ? 'Not in this build.' : 'No page here in this build: this page was removed.'} />
  )
  const one = (size: Size | undefined, frame: ReactNode) => (
    <div className="frames frames-one" style={columns([width(size)])}>
      {frame}
    </div>
  )

  // A page whose PDF changed but draws the same pixels: its pill says so ("text changed", "same pixels")
  if (p.op === 'unchanged') return one(headSize, <Frame label={pdfChanged ? '' : 'No changes'}>{head}</Frame>)

  // One version: the baseline as it was for this build, or this build's. An added page has no baseline and a removed
  // one no new version, so they show the side they have.
  if ((mode === 'base' && p.base_url) || (mode === 'head' && !p.head_url && p.base_url)) {
    return one(baseSize, <Frame label={old === 'Baseline' ? 'Baseline at that time' : old}>{base}</Frame>)
  }
  if ((mode === 'head' && p.head_url) || (mode === 'base' && !p.base_url && p.head_url)) {
    return one(
      headSize,
      <Frame label="This build" tone="accent">
        {head}
      </Frame>,
    )
  }

  const bothSides = !!(p.base_url && p.head_url)
  const canvas = canvasOf(baseSize, headSize)

  if (mode === 'diff' && bothSides) {
    return one(
      canvas,
      <Frame label="Diff" tone="changed">
        {p.overlay_url ? (
          <Shot size={canvas} scale={scale}>
            <PresignedImg src={p.overlay_url} draggable={false} alt={`${name}, diff${pageWords(p, kind)}`} loading="lazy" onExpired={onExpired} />
            <Overlays page={p} style={highlight} />
            {/* The diff is drawn in this build's coordinates: new comments go on this build's image. */}
            <SidePins page={p.position} side="base" size={baseSize} canvas={canvas} />
            <SidePins page={p.position} side="head" size={headSize} canvas={canvas} />
          </Shot>
        ) : (
          <Missing text={kind === 'image' ? 'No diff image. Use side by side.' : 'No diff image for this page. Use side by side.'} />
        )}
      </Frame>,
    )
  }

  if (mode === 'slider' && bothSides) {
    return (
      <Slider page={p} highlight={highlight} onExpired={onExpired} name={name} scale={scale} base={baseSize} head={headSize} onLoad={note} />
    )
  }

  return (
    // A page only one side has (inserted or removed): the empty side takes the other's width, so the pair stays centred.
    <div className="frames" style={columns([width(baseSize) ?? width(headSize), width(headSize) ?? width(baseSize)])}>
      <Frame label={old} tone={p.op === 'removed' ? 'removed' : undefined}>
        {base}
      </Frame>
      <Frame label={p.op === 'inserted' ? 'This build, inserted' : 'This build'} tone={p.op === 'inserted' ? 'added' : 'accent'}>
        {head}
      </Frame>
    </div>
  )
}

function Slider({
  page: p,
  highlight,
  onExpired,
  name,
  scale,
  base,
  head,
  onLoad,
}: {
  page: PageRow
  highlight: Highlight
  onExpired: () => void
  name: string
  scale: number
  base: Size | undefined
  head: Size | undefined
  onLoad: (side: 'base' | 'head') => (e: SyntheticEvent<HTMLImageElement>) => void
}) {
  const old = useContext(OldSide)
  const { zoom } = useContext(ZoomContext)
  const [fade, setFade] = useState(false)
  // A resized page or screenshot: both images sit top-left on a canvas the size of the larger one, at one scale, so
  // the line compares like with like; the area one of them doesn't cover shows as a checkerboard.
  const canvas = base && head ? canvasOf(base, head) : undefined
  const resized = !!(base && head && (base[0] !== head[0] || base[1] !== head[1]))
  // Each image at its share of the canvas's width, pinned top-left; until the sizes are known, the base sets the height.
  const place = (size: Size | undefined): CSSProperties =>
    canvas && size
      ? { position: 'absolute', top: 0, left: 0, width: `${(size[0] / canvas[0]) * 100}%`, height: 'auto' }
      : { width: '100%' }
  const width = canvas ? shotWidth(canvas, scale, zoom) : undefined
  return (
    <div className="frames frames-one" style={columns([width])}>
      <figure className="frame">
        <figcaption>
          <span className="frame-label" data-tone="accent">
            {fade ? `${old}, fading to this build` : `${old} | This build`}
          </span>
          <div className="seg seg-sm" role="radiogroup" aria-label="Slider style">
            <button type="button" role="radio" aria-checked={!fade} className="seg-btn" onClick={() => setFade(false)}>
              Swipe
            </button>
            <button type="button" role="radio" aria-checked={fade} className="seg-btn" onClick={() => setFade(true)}>
              Fade
            </button>
          </div>
          {resized && base && head && (
            <span className="muted mono slider-sizes">
              {base[0]}×{base[1]} → {head[0]}×{head[1]}
            </span>
          )}
        </figcaption>
        <div className="shot-scroll" data-zoom={zoom}>
          <SliderStage
            fade={fade}
            label={fade ? `How much of this build shows over the ${old.toLowerCase()}` : `Divider between the ${old.toLowerCase()} and this build`}
            className={resized ? 'slider-resized' : undefined}
            style={{
              ...(canvas ? { aspectRatio: `${canvas[0]} / ${canvas[1]}` } : {}),
              ...(width ? { width: zoom === 'fit' ? `min(100%, ${width})` : width } : {}),
            }}
            base={
              <PresignedImg src={p.base_url!} alt={`${name}, ${old.toLowerCase()}`} draggable={false} onExpired={onExpired} onLoad={onLoad('base')} className="slider-img" style={place(base)} />
            }
            head={
              <PresignedImg src={p.head_url!} alt={`${name}, this build`} draggable={false} onExpired={onExpired} onLoad={onLoad('head')} className="slider-img" style={place(head)} />
            }
          >
            {(pos) => (
              <>
                <Overlays page={p} style={highlight} />
                {/* Each side's pins show, and take presses, on its own side of the divider: a comment goes on the image
                    where the press starts, and on the line counts as this build. In Fade, comments go on this build. */}
                <SidePins
                  page={p.position}
                  side="base"
                  size={base}
                  canvas={canvas}
                  clip={fade || !base || !canvas ? 'inset(0 100% 0 0)' : `inset(0 ${100 - Math.min(100, pos / (base[0] / canvas[0]))}% 0 0)`}
                />
                <SidePins
                  page={p.position}
                  side="head"
                  size={head}
                  canvas={canvas}
                  clip={fade || !head || !canvas ? undefined : `inset(0 0 0 ${Math.min(100, pos / (head[0] / canvas[0]))}%)`}
                />
              </>
            )}
          </SliderStage>
        </div>
      </figure>
    </div>
  )
}

function TextDiff({ lines }: { lines: TextLine[] }) {
  const added = lines.filter((l) => l.tag === '+').length
  const removed = lines.filter((l) => l.tag === '-').length
  return (
    <details className="text-diff" open={lines.length <= 60}>
      <summary>
        Text changes
        {added > 0 && <span className="td-add mono">+{added}</span>}
        {removed > 0 && <span className="td-del mono">−{removed}</span>}
      </summary>
      <pre>
        {lines.map((l, i) => (
          <span key={i} className="td-line" data-tag={l.tag === '+' ? 'add' : l.tag === '-' ? 'del' : 'ctx'}>
            <span className="td-gutter" aria-hidden>
              {l.tag === ' ' ? ' ' : l.tag === '-' ? '−' : '+'}
            </span>
            <span className="td-text">{l.text || ' '}</span>
            {'\n'}
          </span>
        ))}
      </pre>
    </details>
  )
}

const ruleSource = { file: 'visualci.yml', test: 'the test', project: 'project settings' } as const

/** The ignore rules applied to both sides of a text comparison, and where each came from. */
function AppliedRules({ rules }: { rules: AppliedIgnoreRule[] }) {
  return (
    <details className="applied-rules">
      <summary>
        {rules.length === 1 ? '1 ignore rule' : `${rules.length} ignore rules`} applied
      </summary>
      <ul>
        {rules.map((r, i) => (
          <li key={i}>
            <span className="muted">
              From {ruleSource[r.source]}
              {r.snapshots && (
                <>
                  {' '}
                  for <code>{r.snapshots}</code>
                </>
              )}
              :
            </span>{' '}
            {[...r.json_paths, ...r.text_patterns].map((v) => (
              <code key={v}>{v}</code>
            ))}
          </li>
        ))}
      </ul>
    </details>
  )
}
