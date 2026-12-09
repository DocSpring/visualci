import {
  Suspense,
  createContext,
  lazy,
  useContext,
  useEffect,
  useRef,
  useState,
  type DragEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
} from 'react'
import { Link } from '@tanstack/react-router'
import { ChatCircleIcon, CheckIcon, RobotIcon, TrashIcon } from '@phosphor-icons/react'
import { useComments } from '../api/hooks'
import type { Anchor, Thread } from '../api/types'
import { Ago, Button, Skeleton } from './ui'
import { loadCommentMarkdown } from './commentMarkdownLoad'
import { toastFailed } from './Toast'
import { Tooltip } from './Tooltip'

// The Markdown parser loads when a snapshot has comments (withCommentMarkdown), not with every page. Should it still be
// on its way, each comment keeps its space with a skeleton, never its raw Markdown.
const CommentMarkdown = lazy(() => loadCommentMarkdown().then((m) => ({ default: m.CommentMarkdown })))

/** A thread being written: on a page (or the whole snapshot), with its pin once the reviewer clicks the image. */
type Draft = { page: number | null; side: 'base' | 'head'; anchor: Anchor }

/** What the old side shows: the baseline, or the previous build's new image (`build` is its number). */
export type Compared = { kind: 'baseline' } | { kind: 'previous'; build: number }

type Ctx = {
  /** The threads listed on this page: drawn on this build, plus the previous build's when the old side shows it. */
  threads: Thread[]
  /** Open threads drawn on other builds of the branch: a muted line each, linking there. */
  elsewhere: Thread[]
  build: number
  compared: Compared
  /** The newest earlier build of this snapshot on the branch, if any. */
  previousBuild: number | null
  /** Show the previous build on the old side, with a thread of it selected. */
  showPrevious: (thread: string) => void
  org: string
  project: string
  canComment: boolean
  canResolve: boolean
  draft: Draft | null
  setDraft: (d: Draft | null) => void
  /** The thread picked by clicking its pin: it's highlighted and scrolled to. */
  selected: string | null
  setSelected: (id: string | null) => void
  api: ReturnType<typeof useComments>
}

const CommentsContext = createContext<Ctx | null>(null)

/** The snapshot page's comment threads, for the pins on its images and the lists under its pages. A thread lives on
 * the build and image it was drawn on: newer builds list an open one as a line linking back, and its pin shows only
 * there (or here, on the old side, while comparing with that build). */
export function CommentsProvider({
  org,
  project,
  build,
  snapshotId,
  threads: all,
  compared,
  previousBuild,
  showPrevious,
  initialThread,
  canComment,
  canResolve,
  children,
}: {
  org: string
  project: string
  build: number
  snapshotId: string
  threads: Thread[]
  compared: Compared
  previousBuild: number | null
  showPrevious: (thread: string) => void
  initialThread?: string
  canComment: boolean
  canResolve: boolean
  children: ReactNode
}) {
  const api = useComments(org, project, build, snapshotId)
  const [draft, setDraft] = useState<Draft | null>(null)
  const [selected, setSelected] = useState<string | null>(initialThread ?? null)
  // A new thread in the address selects it: set while rendering, React's way to follow a prop without an extra render.
  const [linked, setLinked] = useState(initialThread)
  if (linked !== initialThread) {
    setLinked(initialThread)
    if (initialThread) setSelected(initialThread)
  }
  const drawnHere = (t: Thread) => t.started_in_build == null || t.started_in_build === build
  const fromPrevious = (t: Thread) => compared.kind === 'previous' && t.started_in_build === compared.build
  const threads = all.filter((t) => drawnHere(t) || fromPrevious(t))
  const elsewhere = all.filter((t) => !t.resolved && !drawnHere(t) && !fromPrevious(t))
  // Esc leaves comment mode.
  useEffect(() => {
    if (!draft) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setDraft(null)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [draft])
  return (
    <CommentsContext.Provider
      value={{
        threads,
        elsewhere,
        build,
        compared,
        previousBuild,
        showPrevious,
        org,
        project,
        canComment,
        canResolve,
        draft,
        setDraft,
        selected,
        setSelected,
        api,
      }}
    >
      {children}
    </CommentsContext.Provider>
  )
}

const useCtx = () => useContext(CommentsContext)

/** Open threads first, numbered in the order they were started, so a pin's number matches its thread. */
function numbered(threads: Thread[], page: number | null) {
  return threads.filter((t) => t.page === page).map((t, i) => ({ thread: t, n: i + 1 }))
}

/** How far (in screen pixels) a press must move to draw an area rather than drop a point. */
const DRAG_THRESHOLD = 6

/** Pins over one side of a page's image. Anchors are in that image's own pixels (`size` is its width and height), so a
 * pin stays on its content when a later build's screenshot grows at the bottom; a pin beyond a smaller image isn't
 * drawn. In comment mode on this page, a click drops a point and a press-and-drag draws an area (mouse or touch);
 * clicking an existing pin opens its thread. */
export function Pins({ page, side, size }: { page: number; side: 'base' | 'head'; size?: [number, number] | null }) {
  const ctx = useCtx()
  const start = useRef<{ x: number; y: number; fx: number; fy: number } | null>(null)
  const [live, setLive] = useState<Anchor | null>(null)
  if (!ctx || !size) return null
  const [width, height] = size
  const { draft, setDraft } = ctx
  // While the old side shows another build's image, new pins go on the new side only.
  const placing = draft !== null && draft.page === page && (side === 'head' || ctx.compared.kind === 'baseline')
  const pins = numbered(ctx.threads, page).filter(
    ({ thread }) => shownOn(thread, ctx) === side && thread.anchor.kind !== 'image' && inside(thread.anchor, width, height),
  )
  // Where the pointer is, in the image's pixels (the displayed image is scaled to fit).
  const pixel = (e: PointerEvent<HTMLSpanElement>) => {
    const r = e.currentTarget.getBoundingClientRect()
    const clamp = (v: number, max: number) => Math.round(Math.min(max, Math.max(0, v)))
    return { fx: clamp(((e.clientX - r.left) / r.width) * width, width), fy: clamp(((e.clientY - r.top) / r.height) * height, height) }
  }
  const box = (a: { fx: number; fy: number }, b: { fx: number; fy: number }): Anchor => ({
    kind: 'box',
    x: Math.min(a.fx, b.fx),
    y: Math.min(a.fy, b.fy),
    w: Math.max(1, Math.abs(a.fx - b.fx)),
    h: Math.max(1, Math.abs(a.fy - b.fy)),
  })
  const handlers = placing
    ? {
        // No text selection or image ghost while drawing.
        onMouseDown: (e: MouseEvent<HTMLSpanElement>) => e.preventDefault(),
        onDragStart: (e: DragEvent<HTMLSpanElement>) => e.preventDefault(),
        onPointerDown: (e: PointerEvent<HTMLSpanElement>) => {
          e.preventDefault()
          start.current = { x: e.clientX, y: e.clientY, ...pixel(e) }
          try {
            // Keep the drag ours when it leaves the image.
            e.currentTarget.setPointerCapture(e.pointerId)
          } catch {
            // Capture isn't available for every pointer; the drag still works inside the image.
          }
        },
        onPointerMove: (e: PointerEvent<HTMLSpanElement>) => {
          const s = start.current
          if (!s) return
          if (Math.hypot(e.clientX - s.x, e.clientY - s.y) >= DRAG_THRESHOLD) setLive(box(s, pixel(e)))
        },
        onPointerUp: (e: PointerEvent<HTMLSpanElement>) => {
          const s = start.current
          start.current = null
          setLive(null)
          if (!s) return
          const dragged = Math.hypot(e.clientX - s.x, e.clientY - s.y) >= DRAG_THRESHOLD
          const anchor: Anchor = dragged ? box(s, pixel(e)) : { kind: 'point', x: s.fx, y: s.fy }
          setDraft({ page, side, anchor })
        },
        onPointerCancel: () => {
          start.current = null
          setLive(null)
        },
      }
    : {}
  return (
    <span className="pins" data-placing={placing || undefined} {...handlers}>
      {pins.map(({ thread: t, n }) => (
        <PinMark
          key={t.id}
          anchor={t.anchor}
          size={size}
          label={String(n)}
          resolved={t.resolved}
          selected={ctx.selected === t.id}
          onSelect={placing ? undefined : () => ctx.setSelected(t.id)}
        />
      ))}
      {live && <PinMark anchor={live} size={size} label="+" draft />}
      {!live && placing && draft.side === side && draft.anchor.kind !== 'image' && (
        <PinMark anchor={draft.anchor} size={size} label="+" draft />
      )}
    </span>
  )
}

/** Which side of this page a thread's pin shows on, if any: its own side on the build it was drawn on (the old side
 * only while that shows the baseline), and the old side for the previous build's new-side threads while comparing with
 * it. */
function shownOn(t: Thread, ctx: Ctx): 'base' | 'head' | null {
  if (t.started_in_build == null || t.started_in_build === ctx.build) {
    return t.side === 'head' || ctx.compared.kind === 'baseline' ? t.side : null
  }
  if (ctx.compared.kind === 'previous' && t.started_in_build === ctx.compared.build && t.side === 'head') return 'base'
  return null
}

/** Whether an anchor starts inside an image of this size (a thread from a taller build can be past a shorter one). */
function inside(anchor: Anchor, width: number, height: number) {
  return anchor.kind === 'image' || (anchor.x <= width && anchor.y <= height)
}

const pct = (v: number, of: number) => `${(v / of) * 100}%`

function PinMark({
  anchor,
  size,
  label,
  resolved,
  draft,
  selected,
  onSelect,
}: {
  anchor: Anchor
  size: [number, number]
  label: string
  resolved?: boolean
  draft?: boolean
  selected?: boolean
  onSelect?: () => void
}) {
  const flags = {
    'data-resolved': resolved || undefined,
    'data-draft': draft || undefined,
    'data-selected': selected || undefined,
  }
  const pin = onSelect ? (
    <button type="button" className="pin pin-button" {...flags} onClick={onSelect} aria-label={`Comment thread ${label}`}>
      {label}
    </button>
  ) : (
    <span className="pin" {...flags}>
      {label}
    </span>
  )
  if (anchor.kind === 'box') {
    return (
      <span
        className="pin-box"
        {...flags}
        style={{
          left: pct(anchor.x, size[0]),
          top: pct(anchor.y, size[1]),
          width: pct(Math.min(anchor.w, size[0] - anchor.x), size[0]),
          height: pct(Math.min(anchor.h, size[1] - anchor.y), size[1]),
        }}
      >
        {pin}
      </span>
    )
  }
  if (anchor.kind !== 'point') return null
  return (
    <span className="pin-point" style={{ left: pct(anchor.x, size[0]), top: pct(anchor.y, size[1]) }}>
      {pin}
    </span>
  )
}

/** The "Comment" button in a page's header. */
export function CommentButton({ page }: { page: number | null }) {
  const ctx = useCtx()
  if (!ctx?.canComment) return null
  const open = ctx.draft?.page === page
  return (
    <span className="comment-tool">
    <Tooltip
      content={
        open
          ? 'Stop placing a comment.'
          : page === 0
            ? 'Comment on this snapshot, then click the image to pin the comment to a spot.'
            : 'Comment on the page in view, then click its image to pin the comment to a spot.'
      }
    >
      <Button
        size="sm"
        variant="ghost"
        aria-pressed={open}
        onClick={() => ctx.setDraft(open ? null : { page, side: 'head', anchor: { kind: 'image' } })}
      >
        {/* One label either way, so nothing beside it moves: pressed says it's on (sc-11140). */}
        <ChatCircleIcon size={14} /> Comment
      </Button>
    </Tooltip>
    </span>
  )
}

/** What a press on the image does while a comment is being placed on this page, shown in its header in the place of
 *  the page's numbers (`.page-status`). Its space is there all along, unseen, so the header never moves when it shows
 *  (sc-11140). `extra` says where it goes in views that show more than one image. */
export function CommentHint({ page, extra }: { page: number | null; extra?: string }) {
  const ctx = useCtx()
  if (!ctx?.canComment) return null
  const text = `Click for a point, drag for an area.${extra ? ` ${extra}` : ''}`
  const placing = ctx.draft !== null && ctx.draft.page === page
  return (
    <>
      <span className="comment-hint-sizer" aria-hidden>
        {text}
      </span>
      <span className="comment-hint" role="status">
        {placing ? text : ''}
      </span>
    </>
  )
}

/** The threads on a page (or, with `page` null, on the whole snapshot), and the composer when it's open here. */
export function PageThreads({ page }: { page: number | null }) {
  const ctx = useCtx()
  if (!ctx) return null
  const list = numbered(ctx.threads, page)
  const composing = ctx.draft !== null && ctx.draft.page === page
  const elsewhere = ctx.elsewhere.filter((t) => t.page === page)
  if (!list.length && !composing && !elsewhere.length) return null
  const open = list.filter(({ thread }) => !thread.resolved)
  const resolved = list.filter(({ thread }) => thread.resolved)
  return (
    <div className="threads">
      {composing && <Composer />}
      <Elsewhere threads={elsewhere} />
      {open.map(({ thread, n }) => (
        <ThreadView key={thread.id} thread={thread} n={n} />
      ))}
      {resolved.length > 0 && (
        <details className="threads-resolved" open={resolved.some(({ thread }) => thread.id === ctx.selected) || undefined}>
          <summary className="muted">
            {resolved.length} resolved {resolved.length === 1 ? 'thread' : 'threads'}
          </summary>
          {resolved.map(({ thread, n }) => (
            <ThreadView key={thread.id} thread={thread} n={n} />
          ))}
        </details>
      )}
    </div>
  )
}

/** Open threads drawn on other builds of the branch: "1 open comment on build #3", linking to where it was drawn. The
 * previous build's opens here, compared with that build, where its pins are on the old side. */
function Elsewhere({ threads }: { threads: Thread[] }) {
  const ctx = useCtx()!
  const byBuild = new Map<number, Thread[]>()
  for (const t of threads) {
    if (t.started_in_build == null) continue
    byBuild.set(t.started_in_build, [...(byBuild.get(t.started_in_build) ?? []), t])
  }
  if (!byBuild.size) return null
  return (
    <ul className="threads-elsewhere">
      {[...byBuild.entries()]
        .sort(([a], [b]) => b - a)
        .map(([number, list]) => {
          const first = list[0]
          const words = `${list.length} open ${list.length === 1 ? 'comment' : 'comments'} on build #${number}`
          return (
            <li key={number}>
              <ChatCircleIcon size={14} aria-hidden="true" />
              {number === ctx.previousBuild || !first.started_in_snapshot ? (
                <button type="button" className="link-btn" onClick={() => ctx.showPrevious(first.id)}>
                  {words}
                </button>
              ) : (
                <Link
                  to="/$org/$project/builds/$number/snapshots/$id"
                  params={{ org: ctx.org, project: ctx.project, number, id: first.started_in_snapshot }}
                  search={{ thread: first.id }}
                >
                  {words}
                </Link>
              )}
              <span className="threads-elsewhere-quote">{first.comments[0]?.body.split('\n')[0]}</span>
            </li>
          )
        })}
    </ul>
  )
}

/** The composer's field takes the keys without scrolling to it: it opens under the page, and the person is about to
 *  click the image above (sc-11140). */
const focusInPlace = (el: HTMLTextAreaElement | null) => el?.focus({ preventScroll: true })

function Composer() {
  const ctx = useCtx()!
  const [body, setBody] = useState('')
  const draft = ctx.draft!
  const image = draft.side === 'head' ? 'new' : 'old'
  const where =
    draft.anchor.kind === 'image'
      ? `The whole ${image} image. Click the image for a point, or drag for an area.`
      : draft.anchor.kind === 'box'
        ? `An area of the ${image} image. Draw again to change it.`
        : `A point on the ${image} image. Click again to move it.`
  return (
    <form
      className="composer"
      onSubmit={(e) => {
        e.preventDefault()
        if (!body.trim()) return
        ctx.api.send.mutate(
          { page: draft.page, side: draft.side, anchor: draft.anchor, body },
          { onSuccess: () => ctx.setDraft(null), onError: toastFailed },
        )
      }}
    >
      <p className="hint">{where}</p>
      <textarea
        ref={focusInPlace}
        className="input"
        rows={3}
        aria-label="Comment"
        placeholder="Ask about this change, or say what's wrong. Markdown works."
        value={body}
        onChange={(e) => setBody(e.target.value)}
      />
      <div className="composer-actions">
        <Button type="submit" variant="primary" size="sm" loading={ctx.api.send.isPending} disabled={!body.trim()}>
          Comment
        </Button>
        <Button size="sm" variant="ghost" onClick={() => ctx.setDraft(null)}>
          Cancel
        </Button>
        <span className="hint">An open thread stops this snapshot being approved until it&rsquo;s resolved.</span>
      </div>
    </form>
  )
}

function ThreadView({ thread, n }: { thread: Thread; n: number }) {
  const ctx = useCtx()!
  const [reply, setReply] = useState('')
  const ref = useRef<HTMLElement>(null)
  const selected = ctx.selected === thread.id
  useEffect(() => {
    if (selected) ref.current?.scrollIntoView({ behavior: 'smooth', block: 'center' })
  }, [selected])
  const pinned = thread.anchor.kind === 'box' ? 'An area' : thread.anchor.kind === 'point' ? 'A point' : 'The whole image'
  return (
    <article ref={ref} className="thread" data-resolved={thread.resolved || undefined} data-selected={selected || undefined}>
      <header className="thread-head">
        <span className="pin" data-resolved={thread.resolved || undefined}>
          {n}
        </span>
        <span className="muted">
          {pinned},{' '}
          {thread.started_in_build != null && thread.started_in_build !== ctx.build
            ? `build #${thread.started_in_build}'s ${thread.side === 'head' ? 'new' : 'old'} image`
            : `${thread.side === 'head' ? 'new' : 'old'} image`}
        </span>
        {ctx.canResolve && (
          <Button
            size="sm"
            variant="ghost"
            loading={ctx.api.resolve.isPending && ctx.api.resolve.variables?.thread === thread.id}
            onClick={() => ctx.api.resolve.mutate({ thread: thread.id, resolved: !thread.resolved })}
          >
            {thread.resolved ? (
              'Reopen'
            ) : (
              <>
                <CheckIcon size={14} /> Resolve
              </>
            )}
          </Button>
        )}
      </header>
      {thread.comments.map((c) => (
        <div key={c.id} className="comment">
          <div className="comment-meta">
            {c.author.kind === 'agent' && <RobotIcon size={14} aria-label="An agent" />}
            <strong>{c.author.kind === 'agent' ? (c.author.agent ?? 'An agent') : (c.author.name ?? 'Someone')}</strong>
            {c.author.kind === 'agent' && c.author.name && <span className="muted">for {c.author.name}</span>}
            <span className="muted">
              <Ago at={c.created_at} />
            </span>
            {ctx.canComment && (
              <Tooltip content="Delete this comment. You can delete your own; admins can delete anyone's.">
                <button type="button" className="comment-delete" aria-label="Delete this comment" onClick={() => ctx.api.remove.mutate(c.id, { onError: toastFailed })}>
                  <TrashIcon size={13} />
                </button>
              </Tooltip>
            )}
          </div>
          <div className="comment-body">
            <Suspense fallback={<Skeleton lines={Math.min(6, c.body.split('\n').length + Math.floor(c.body.length / 70))} />}>
              <CommentMarkdown text={c.body} />
            </Suspense>
          </div>
        </div>
      ))}
      {ctx.canComment && (
        <form
          className="reply"
          onSubmit={(e) => {
            e.preventDefault()
            if (!reply.trim()) return
            ctx.api.send.mutate({ thread: thread.id, body: reply }, { onSuccess: () => setReply('') })
          }}
        >
          <input
            className="input"
            aria-label="Reply"
            placeholder={thread.resolved ? 'Reply (reopens the thread)' : 'Reply'}
            value={reply}
            onChange={(e) => setReply(e.target.value)}
          />
          <Button type="submit" size="sm" disabled={!reply.trim()}>
            Reply
          </Button>
        </form>
      )}
    </article>
  )
}
