import { useEffect, useRef, useState, type ButtonHTMLAttributes, type CSSProperties, type ReactNode } from 'react'
import { CheckIcon, CopyIcon, WarningCircleIcon } from '@phosphor-icons/react'
import type { BuildSummary, ReviewState, SnapshotReview, SnapshotState, Stats } from '../api/types'
import { errorMessage } from '../api/client'
import { fullDate, n, timeAgo } from '../lib/format'
import { Help, Hint } from './Tooltip'
import { baselineBuild } from '../lib/review'

export { Help }

export type Tone = 'neutral' | 'changed' | 'added' | 'removed' | 'info' | 'accent'

/** A pill; with `hint`, hovering, focusing or tapping it explains what it means. */
export function Pill({ tone = 'neutral', children, hint }: { tone?: Tone; children: ReactNode; hint?: ReactNode }) {
  const pill = (
    <span className="pill" data-tone={tone}>
      {children}
    </span>
  )
  return hint ? <Hint content={hint}>{pill}</Hint> : pill
}

/** What an unstable snapshot's (?) says, by how it was found (`snapshots.unstable`). */
export const UNSTABLE = {
  runs: "It differed between this build's own test runs (visualci test --runs), so the change may be the test's, not the code's. Check before approving.",
  rerun: "Another build of this commit came out differently: maybe a clock, an animation or a font, not the code. Check before approving.",
  capture: 'It kept changing while it was captured: no two screenshots in a row matched. Something was still loading or moving. Check before approving.',
} as const

/** How it was found, before the likely cause the server read from the two captures (`unstable_fix`). */
const UNSTABLE_SEEN = {
  runs: "It differed between this build's own test runs.",
  rerun: 'Another build of this commit came out differently.',
} as const

/**
 * A snapshot that came out differently between runs of its commit: the word, and a (?) saying what it means. With
 * `fix`, the (?) names the likely cause and what to change in the test.
 */
export function UnstablePill({ how, fix }: { how: keyof typeof UNSTABLE; fix?: string | null }) {
  return (
    <span className="pill" data-tone="neutral">
      unstable
      <Help label="What does unstable mean?">{fix ? `${UNSTABLE_SEEN[how]} ${fix}` : UNSTABLE[how]}</Help>
    </span>
  )
}

/**
 * The hints beside a snapshot's state, on the build page and the snapshot page: unstable (it differed between runs of
 * its commit), else flaky? (it flipped back and forth over recent builds), and "Same as build #N" (a revert?).
 */
export function SnapshotHints({
  s,
}: {
  s: { state: SnapshotState; unstable?: keyof typeof UNSTABLE | null; unstable_fix?: string | null; flaky?: boolean; same_as_build?: number }
}) {
  return (
    <>
      {s.unstable && s.state !== 'unchanged' && s.state !== 'ignored' ? (
        <UnstablePill how={s.unstable} fix={s.unstable_fix} />
      ) : s.flaky && (
        <Pill
          tone="neutral"
          hint="It flipped back and forth over this branch's recent builds: maybe the time, an animation or a font, not a real change. Check before approving."
        >
          flaky?
        </Pill>
      )}
      {s.same_as_build != null && (
        <Pill tone="neutral" hint="Its content matches this earlier build: a revert, a flip whose baseline changed, or a branch behind the default branch. Was undoing that intended?">
          Same as build #{s.same_as_build} (a revert?)
        </Pill>
      )}
    </>
  )
}

const snapshotTone: Record<SnapshotState, Tone> = {
  changed: 'changed',
  added: 'added',
  removed: 'removed',
  failed: 'removed',
  unchanged: 'neutral',
  ignored: 'neutral',
  pending: 'info',
}

/** With `toleratedPixels`, pages within `max_changed` say so in place of "unchanged": the two side by side read as a
 * contradiction, and the pixels are shown, never hidden. */
export function StatePill({ state, toleratedPixels, limit }: { state: SnapshotState; toleratedPixels?: number; limit?: string | null }) {
  if (toleratedPixels !== undefined) {
    return (
      <Pill tone="info" hint={toleranceHint(limit)}>
        within tolerance · {n(toleratedPixels)} px
      </Pill>
    )
  }
  return <Pill tone={snapshotTone[state]}>{state}</Pill>
}

/** A new snapshot that became the baseline by itself, in place of approve and reject (`becameBaseline`). */
export function BaselinePill() {
  return (
    <Pill tone="added" hint="New in the first build: it's the baseline later builds compare with, so there's nothing to review">
      baseline
    </Pill>
  )
}

/** A within-tolerance pill's hint: the limit when known (sc-10700). */
export const toleranceHint = (limit?: string | null) =>
  limit
    ? `Changed pixels, within the max_changed of ${limit} a page (from the project's settings or visualci.yml)`
    : "Changed pixels, within the project's or visualci.yml's max_changed"

export function ReviewPill({ review }: { review: ReviewState | SnapshotReview }) {
  switch (review) {
    case 'approved':
      return <Pill tone="added">approved</Pill>
    case 'rejected':
      return <Pill tone="removed">rejected</Pill>
    case 'pending':
      return <Pill tone="changed">needs review</Pill>
    case 'auto_approved':
      return <Pill hint="Nothing needed a person: the build was approved automatically">auto-approved</Pill>
    case 'superseded':
      return <Pill hint="A later build's review covered these changes">superseded</Pill>
    case 'closed':
      return <Pill hint="Closed without merging, or its branch was deleted">closed</Pill>
    default:
      return null
  }
}

/** What a reviewer wants to know about a build in one or two pills. */
export function BuildResult({ build }: { build: BuildSummary }) {
  if (build.state === 'receiving' || build.state === 'processing') {
    return (
      <span className="result">
        <Pill tone="info">
          <Spinner small /> {build.state}
        </Pill>
      </span>
    )
  }
  if (build.state === 'failed' && build.error_code === 'timed_out') {
    return (
      <span className="result">
        <Pill tone="removed" hint="No uploads for the project's receive timeout: its CI job most likely stopped before finalizing">
          timed out
        </Pill>
      </span>
    )
  }
  if (build.state === 'failed') {
    return (
      <span className="result">
        <Pill tone="removed">build failed</Pill>
      </span>
    )
  }
  // A suite's first CI build: everything is new and becomes the baseline, so nothing "changed".
  if (baselineBuild(build)) {
    return (
      <span className="result">
        <Pill tone="added" hint="The first build: what it sent is the baseline later builds compare with">
          baseline
        </Pill>
      </span>
    )
  }
  // Held for a review with no change of its own (an earlier build's unreviewed changes it can't see, or a merge it
  // took without waiting): only the review pill says so. Once its changes are approved, "approved" is where it stands
  // and the counts beside it say what changed (the API's `result`).
  const { changed, added, removed, config } = build.stats
  const held = changed + added + removed + config === 0
  const settled = build.review_state === 'approved' || build.review_state === 'auto_approved'
  return (
    <span className="result">
      {build.conclusion === 'unchanged' && <Pill>no changes</Pill>}
      {build.conclusion === 'changes' && !held && !settled && <Pill tone="changed">changes</Pill>}
      {build.conclusion === 'failed' && <Pill tone="removed">failures</Pill>}
      {build.review_state !== 'none' && <ReviewPill review={build.review_state} />}
    </span>
  )
}

const statOrder: { key: keyof Stats; label: string; tone: Tone }[] = [
  { key: 'config', label: 'config change', tone: 'changed' },
  { key: 'changed', label: 'changed', tone: 'changed' },
  { key: 'added', label: 'added', tone: 'added' },
  { key: 'removed', label: 'removed', tone: 'removed' },
  { key: 'failed', label: 'failed', tone: 'removed' },
  { key: 'pending', label: 'pending', tone: 'info' },
  { key: 'ignored', label: 'ignored', tone: 'neutral' },
  { key: 'unchanged', label: 'unchanged', tone: 'neutral' },
]

/** "1 changed  97 unchanged": only the non-zero counts, in review order. */
export function StatCounts({ stats, limit }: { stats: Stats; limit?: number }) {
  const shown = statOrder.filter((s) => stats[s.key] > 0)
  const list = limit ? shown.slice(0, limit) : shown
  if (stats.total === 0) return <span className="muted">no snapshots</span>
  return (
    <span className="stat-counts">
      {list.map((s) => (
        <span key={s.key} className="stat-count" data-tone={s.tone}>
          <b>{n(stats[s.key])}</b> {s.label}
        </span>
      ))}
    </span>
  )
}

/** "3 hours ago", with the full date and time on hover, focus or a tap. */
export function Ago({ at, hint }: { at: string; hint?: ReactNode }) {
  return <Hint content={hint ?? fullDate(at)}>{timeAgo(at)}</Hint>
}

export function Spinner({ small }: { small?: boolean }) {
  return <span className={small ? 'spinner spinner-sm' : 'spinner'} role="status" aria-label="Loading" />
}

export function Skeleton({ lines = 3, height }: { lines?: number; height?: number }) {
  return (
    <div className="skeleton-stack" aria-busy="true" aria-label="Loading">
      {Array.from({ length: lines }, (_, i) => (
        <div key={i} className="skeleton" style={{ height: height ?? 18, width: i === lines - 1 ? '62%' : '100%' }} />
      ))}
    </div>
  )
}

export function ErrorBox({ error, title = 'Couldn’t load this' }: { error: unknown; title?: string }) {
  return (
    <div className="notice" data-tone="removed" role="alert">
      <WarningCircleIcon size={18} weight="bold" aria-hidden />
      <div>
        <strong>{title}</strong>
        <div>{errorMessage(error)}</div>
      </div>
    </div>
  )
}

/** `wide`: the page's content width, for an empty state that holds code (an empty project's CI setup). */
export function Empty({ title, children, wide }: { title: string; children?: ReactNode; wide?: boolean }) {
  return (
    <div className={wide ? 'empty empty-wide' : 'empty'}>
      <h3>{title}</h3>
      {children}
    </div>
  )
}

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: 'primary' | 'secondary' | 'ghost' | 'danger' | 'destructive' | 'approve'
  size?: 'sm' | 'md'
  loading?: boolean
}

export function Button({ variant = 'secondary', size = 'md', loading, children, disabled, className, ...rest }: ButtonProps) {
  return (
    <button
      type="button"
      {...rest}
      disabled={disabled || loading}
      data-loading={loading || undefined}
      className={['btn', `btn-${variant}`, size === 'sm' ? 'btn-sm' : '', className ?? ''].join(' ')}
    >
      {/* The label stays (unseen) while loading, under the spinner, so the button keeps its width (sc-11140). */}
      <span className="btn-label">{children}</span>
      {loading && <Spinner small />}
    </button>
  )
}

/** A label that changes ("Approve", then "Approved") in a slot as wide as the widest it can be, so what's beside it
 *  never moves (sc-11140). `reserve` holds the longest texts it can show, `text` the one it shows. */
export function SteadyLabel({ text, reserve }: { text: string; reserve: string[] }) {
  return (
    <span className="steady-label">
      {reserve.map((r) => (
        <span key={r} className="steady-sizer" aria-hidden>
          {r}
        </span>
      ))}
      <span>{text}</span>
    </span>
  )
}

/** `name`: what a screen reader hears when the visible label alone is ambiguous (two Copy buttons side by side). */
export function CopyButton({ text, label = 'Copy', name }: { text: string; label?: string; name?: string }) {
  const [copied, setCopied] = useState(false)
  const timer = useRef<number | undefined>(undefined)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  return (
    <Button
      size="sm"
      variant="ghost"
      aria-label={copied ? 'Copied' : (name ?? label)}
      onClick={async () => {
        try {
          await navigator.clipboard.writeText(text)
          setCopied(true)
          window.clearTimeout(timer.current)
          timer.current = window.setTimeout(() => setCopied(false), 1600)
        } catch {
          // Clipboard blocked (insecure origin): the text stays selectable.
        }
      }}
    >
      {copied ? <CheckIcon size={14} weight="bold" /> : <CopyIcon size={14} />}
      {copied ? 'Copied' : label}
    </Button>
  )
}

export function CodeBlock({ code, label, wrap }: { code: string; label?: string; wrap?: boolean }) {
  return (
    <figure className={wrap ? 'code code-wrap' : 'code'}>
      <div className="code-head">
        <span>{label ?? 'shell'}</span>
        <CopyButton text={code.replace(/^\$ /gm, '')} />
      </div>
      <pre>
        <code>
          {/* A line each, so a line that wraps (on a phone, or `wrap`) goes on under its own text, not at the margin */}
          {code.split('\n').map((line, i) => (
            <span key={i} className="code-line" style={{ '--indent': line.length - line.trimStart().length } as CSSProperties}>
              {line || ' '}
            </span>
          ))}
        </code>
      </pre>
    </figure>
  )
}

export function Kbd({ children }: { children: ReactNode }) {
  return <kbd className="kbd">{children}</kbd>
}

export function Avatar({ name, url, size = 26 }: { name: string; url: string | null; size?: number }) {
  if (url) return <img className="avatar" src={url} alt="" width={size} height={size} />
  return (
    <span className="avatar avatar-initial" style={{ width: size, height: size }} aria-hidden>
      {name.slice(0, 1).toUpperCase()}
    </span>
  )
}

export function Field({
  label,
  hint,
  error,
  htmlFor,
  children,
}: {
  label: string
  hint?: ReactNode
  error?: ReactNode
  htmlFor: string
  children: ReactNode
}) {
  return (
    <div className="field">
      <span className="field-label">
        <label htmlFor={htmlFor}>{label}</label>
        {hint && <Help label={`About ${label.toLowerCase()}`}>{hint}</Help>}
      </span>
      {children}
      {error && (
        <div className="field-error" role="alert">
          {error}
        </div>
      )}
    </div>
  )
}
