import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Link, getRouteApi, useNavigate } from '@tanstack/react-router'
import { ArrowLeftIcon, CaretDownIcon, CaretLeftIcon, CaretRightIcon, CheckIcon, KeyboardIcon, XIcon } from '@phosphor-icons/react'
import { useBuild } from '../api/build'
import { useReview, useSnapshot } from '../api/hooks'
import { usePageAction, useUndoPageAction } from '../api/pageExceptions'
import type { AppliedIgnoreRule, BuildDetail, MovedLine, PageRow, SnapshotData, SnapshotRow, SnapshotState, TextLine } from '../api/types'
import { CommentButton, CommentHint, CommentsProvider, PageThreads } from '../components/Comments'
import { QueryState } from '../components/QueryState'
import { useExpiredRefetch } from '../components/PresignedImg'
import { BaselinePill, Button, Kbd, Pill, ReviewPill, SnapshotHints, StatePill, SteadyLabel } from '../components/ui'
import { Hint, Tooltip } from '../components/Tooltip'
import { Select } from '../components/Select'
import { PageActions, type PageAction } from '../components/PageActions'
import { IgnoredBy } from '../components/IgnoredBy'
import { toast, toastFailed } from '../components/Toast'
import { ReviewNoteButton, ReviewNoteField, useReviewNote } from '../components/ReviewNote'
import { n, percent, plural } from '../lib/format'
import { usePersistentState } from '../lib/theme'
import { ShortcutHelp } from '../components/ShortcutHelp'
import { approvedElsewhereLabel, becameBaseline, compareForReview, reviewable, useReviewOrder, type ReviewOrder } from '../lib/review'
import { TextSnapshot, textHunks } from '../components/TextSnapshot'
import { HIGHLIGHTS, type Highlight } from '../components/Regions'
import { RegionCount } from '../components/FaintAreas'
import { MovedHint } from '../components/MovedBlocks'
import { OneSide, RenderWarning } from '../components/RenderWarning'
import { sizeChange } from '../lib/paper'
import { opLabel, pageCount, pageTitle, pageTone, pillLabel, shownOp, toleratedPixels } from '../lib/pageLabels'
import { NEW, OLD, OldSide, PageImages } from '../components/PageImages'
import { SourceRectsContext, sourceRectsOf } from '../components/SourceRects'
import { SNAPSHOT_MODES, type SnapshotMode, oneSided, showsComparison, showsViewer } from '../lib/snapshotModes'
import { useModeHighlight } from '../lib/highlightPrefs'
import { ZOOMS, ZoomContext, zoomLabel, type Zoom } from '../lib/zoom'
import { NotCarriedLabel } from '../components/NotCarriedLabel'

const route = getRouteApi('/_app/$org/$project/builds/$number/snapshots/$id')

const MODES = SNAPSHOT_MODES
type Mode = SnapshotMode
const modeLabel: Record<Mode, string> = {
  side: 'Side by side',
  diff: 'Diff',
  slider: 'Slider',
  base: OLD,
  head: NEW,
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

const highlightLabel: Record<Highlight, string> = { boxes: 'Boxes', outline: 'Outline', dim: 'Dim the rest', off: 'Off' }
const HIGHLIGHT_OPTIONS = HIGHLIGHTS.map((h) => ({ value: h, label: highlightLabel[h] }))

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
  const undoPageAction = useUndoPageAction(org, project, number)
  const onExpired = useExpiredRefetch(q.refetch)

  const [mode, setMode] = usePersistentState<Mode>('vci-view-mode', 'side', MODES)
  const linkedMode = search.mode
  useEffect(() => {
    if (linkedMode) setMode(linkedMode)
  }, [linkedMode, setMode])
  const [highlight, setHighlight] = useModeHighlight(mode)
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
  // Every page unchanged, or only one side with pages (a PDF that went to none or came from none): no views of a
  // change and no highlight, only the images
  const ops = pages.map(shownOp)
  const onlyOneSide = viewer && oneSided(ops)
  const comparing = viewer && showsComparison(ops) && !onlyOneSide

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
          onError: toastFailed,
        },
      )
    },
    [review, id, nextToReview, navigate, org, project, number, note],
  )

  // Another snapshot starts at its first page, at the top: the state is reset while rendering, the scroll after.
  const [shownId, setShownId] = useState(id)
  if (shownId !== id) {
    setShownId(id)
    setActive(0)
    setFullText(false)
  }
  useEffect(() => {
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
          if (!comparing) return
          setMode(MODES[Number(e.key) - 1])
          break
        case 'z':
          if (isText) return
          setZoom((z) => ZOOMS[(ZOOMS.indexOf(z) + 1) % ZOOMS.length])
          break
        case 'h':
          if (!comparing) return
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
  }, [active, stops, isText, comparing, goTo, setMode, setHighlight, canReview, review.isPending, doReview, next, prev, navigate, org, project, number])

  if (!q.data) return <QueryState error={q.error} isPending={q.isPending} />
  const { snapshot, moved_lines } = q.data
  const changedPages = pages.filter((p) => shownOp(p) !== 'unchanged').length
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
    <OldSide.Provider value={comparedPrevious ? `Build #${previous.build}` : OLD}>
    <ZoomContext.Provider value={zoomValue}>
    <SourceRectsContext.Provider value={sourceRectsOf(snapshot, current?.derived?.state === 'moved')}>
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
              <StatePill state={snapshot.state} toleratedPixels={toleratedPixels(pages)} limit={pages.find((p) => p.max_changed)?.max_changed} />
              <ReviewPill review={snapshot.review} />
              <SnapshotHints s={snapshot} />
              {snapshot.platform && <span className="mono muted">{snapshot.platform}</span>}
              {!isText && snapshot.kind !== 'image' && pages.length > 0 && (
                <span className="muted">
                  {pageCount(pages)}
                </span>
              )}
              {previous && (
                <span className="compared-with">
                  <span className="muted" id="compared-with">
                    Compared with
                  </span>
                  <span className="seg seg-sm" role="radiogroup" aria-labelledby="compared-with">
                    <Tooltip content="Compare with the approved baseline. Review, the VisualCI check and credits always use it.">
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

        {comparing && (
        <div className="seg view-modes" role="radiogroup" aria-label="View mode">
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
          {comparing && (
            <span className="highlight-pick">
              <span aria-hidden>Highlight</span>
              <Tooltip content={<>How the changed regions are marked on the images. <Kbd>h</Kbd> turns the marks off and on.</>}>
                <Select size="sm" className="select-fit" aria-label="Highlight" value={highlight} onValueChange={setHighlight} options={HIGHLIGHT_OPTIONS} />
              </Tooltip>
            </span>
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
          {build && becameBaseline(build, snapshot) && <BaselinePill />}
          {canReview && (
            <span className="review-decide">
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
                  <CheckIcon size={14} weight="bold" /> <SteadyLabel text={snapshot.review === 'approved' ? 'Approved' : 'Approve'} reserve={['Approved']} />
                </Button>
              </Tooltip>
            </span>
          )}
        </div>
        {canReview && <ReviewNoteField note={note} />}
        {q.data.review_refused && build && reviewable(build, snapshot) && <p className="muted review-refused">{q.data.review_refused}</p>}
      </div>

      {help && <ShortcutHelp onClose={() => setHelp(false)} canReview={canReview} isText={isText} comparing={comparing} />}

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

      {current?.derived && <p className="notice review-notice">{current.derived.label}</p>}

      {current?.not_carried && (
        <p className="notice review-notice">
          <NotCarriedLabel org={org} project={project} hint={current.not_carried} />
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
                  {comparing && <span className="rail-op">{opLabel(p)}</span>}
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
          {onlyOneSide && <OneSide removed={ops[0] === 'removed'} />}
          {!onlyOneSide && snapshot.warning && <RenderWarning warning={snapshot.warning} changes={snapshot.structure_changes} />}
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
              plain={!comparing}
              alone={onlyOneSide}
              manyPages={pages.length > 1}
              snapshot={q.data!}
              build={build}
              onExpired={onExpired}
              action={pageAction}
              undo={undoPageAction}
            />
          ))}
        </div>
      </div>
      )}
    </div>
    </SourceRectsContext.Provider>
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

type PageViewProps = {
  index: number
  page: PageRow
  mode: Mode
  highlight: Highlight
  active: boolean
  collapsedByDefault: boolean
  /** Every page unchanged: the image alone, under the snapshot's header, which already names it and says so */
  plain: boolean
  /** Only one side has pages (a PDF that went to none, or came from none): the page shows the side it has */
  alone: boolean
  /** More than one page: each plain page says which it is */
  manyPages: boolean
  snapshot: SnapshotData
  build: BuildDetail | undefined
  onExpired: () => void
  action: ReturnType<typeof usePageAction>
  undo: ReturnType<typeof useUndoPageAction>
  ref: (el: HTMLElement | null) => void
}

function PageView(props: PageViewProps) {
  const { index, page: p, mode, highlight, active, collapsedByDefault, plain, alone, manyPages, snapshot, build, onExpired, action, undo, ref } = props
  const [open, setOpen] = useState(!collapsedByDefault)
  // A page that draws the same pixels shows as unchanged: one image, no diff views
  const shown = useMemo(() => ({ ...p, op: shownOp(p) }), [p])
  const images = (
    <PageImages page={shown} mode={mode} highlight={highlight} onExpired={onExpired} name={snapshot.snapshot.name} kind={snapshot.snapshot.kind} alone={alone} />
  )

  // Nathan, 9 Dec 2026: "just show the image". A PDF's pages say which page they are, and nothing else.
  if (plain) {
    return (
      <article ref={ref} data-index={index} className="page-plain" data-op={shown.op}>
        <header className="page-plain-head">
          {manyPages && <strong>{pageTitle(p)}</strong>}
          <span className="page-status">
            <CommentHint page={p.position} />
          </span>
        </header>
        {images}
        <PageThreads page={p.position} />
      </article>
    )
  }
  const d = p.diff
  const actionable = p.op === 'changed' && p.state === 'changed' && build?.mode === 'ci'
  const busy = (a: PageAction) =>
    action.isPending && action.variables?.position === p.position && action.variables.action === a

  return (
    <article ref={ref} data-index={index} className="page-row" data-op={shownOp(p)} data-active={active || undefined}>
      <header className="page-row-head">
        <button type="button" className="page-row-title" onClick={() => setOpen((o) => !o)} aria-expanded={open}>
          <CaretDownIcon size={14} className="caret" data-open={open || undefined} aria-hidden />
          <strong>{snapshot.snapshot.kind === 'image' ? snapshot.snapshot.name : pageTitle(p)}</strong>
        </button>
        <Pill tone={pageTone(p)}>{pillLabel(p)}</Pill>
        {p.state === 'ignored' && p.ignored_by && <IgnoredBy by={p.ignored_by} canRemove={snapshot.can_review !== false} />}
        {/* The page's numbers, and in their place while a comment is placed here, what a press does. */}
        <span className="page-status">
          {d && (
            <span className="diff-stats mono muted">
              {d.size_changed ? (
                // The size is the change: a page laid out again has no pixel count worth reading.
                <span>{p.base_size && p.head_size ? sizeChange(p.base_size, p.head_size) : 'size changed'}</span>
              ) : (
                <>
                  <span>
                    {n(d.changed_pixels)} px ({percent(d.changed_fraction)})
                  </span>
                  <RegionCount diff={d} />
                  {d.anti_aliased_pixels > 0 && <span>{n(d.anti_aliased_pixels)} anti-aliased</span>}
                  {d.masked.length > 0 && (
                    <Hint content="Ignore rules in visualci.yml or the project's settings leave the hatched areas out of the comparison.">
                      {d.masked_pixels > 0 ? `${n(d.masked_pixels)} px masked` : plural(d.masked.length, 'masked area')}
                    </Hint>
                  )}
                </>
              )}
              <MovedHint diff={d} />
            </span>
          )}
          {snapshot.snapshot.kind !== 'text' && <CommentHint page={p.position} extra={hintFor(mode, shown)} />}
        </span>
        {actionable && (
          <PageActions
            busy={busy}
            onAction={(a) => {
              // Undo sits in the toast: the action's effect on later builds is easy to miss, so taking it back is one click.
              const v = { snapshotId: snapshot.snapshot.id, position: p.position, action: a }
              const undoIt = { label: 'Undo', run: () => undo.mutate(v, { onError: toastFailed }) }
              action.mutate(v, { onSuccess: () => toast(a === 'ignore' ? 'Ignored.' : 'Also accepted.', 'success', undoIt), onError: toastFailed })
            }}
          />
        )}
      </header>

      {open && (
        <>
          {images}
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
