import { useEffect, useId, useLayoutEffect, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { CheckIcon, CopyIcon, QuestionIcon, WarningCircleIcon } from '@phosphor-icons/react'
import type { BuildSummary, ReviewState, SnapshotReview, SnapshotState, Stats } from '../api/types'
import { errorMessage } from '../api/client'
import { n } from '../lib/format'

export type Tone = 'neutral' | 'changed' | 'added' | 'removed' | 'info' | 'accent'

export function Pill({ tone = 'neutral', children, title }: { tone?: Tone; children: ReactNode; title?: string }) {
  return (
    <span className="pill" data-tone={tone} title={title}>
      {children}
    </span>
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

export function StatePill({ state }: { state: SnapshotState }) {
  return <Pill tone={snapshotTone[state]}>{state}</Pill>
}

export function ReviewPill({ review }: { review: ReviewState | SnapshotReview }) {
  switch (review) {
    case 'approved':
      return <Pill tone="added">approved</Pill>
    case 'rejected':
      return <Pill tone="removed">rejected</Pill>
    case 'pending':
      return <Pill tone="changed">needs review</Pill>
    case 'auto_approved':
      return <Pill title="Nothing needed a person: the build was approved automatically">auto-approved</Pill>
    case 'superseded':
      return <Pill title="A later build's review covered these changes">superseded</Pill>
    case 'closed':
      return <Pill title="Its pull request was closed without merging, or its branch was deleted">closed</Pill>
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
        <Pill tone="removed" title="No uploads for the project's receive timeout: its CI job most likely stopped before finalizing">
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
  const s = build.stats
  if (build.review_state === 'auto_approved' && s.changed === 0 && s.removed === 0 && s.failed === 0 && s.added > 0) {
    return (
      <span className="result">
        <Pill tone="added" title="The first build: what it sent is the baseline later builds compare with">
          baseline
        </Pill>
      </span>
    )
  }
  return (
    <span className="result">
      {build.conclusion === 'unchanged' && <Pill>no changes</Pill>}
      {build.conclusion === 'changes' && <Pill tone="changed">changes</Pill>}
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
      {loading && <Spinner small />}
      {children}
    </button>
  )
}

export function CopyButton({ text, label = 'Copy' }: { text: string; label?: string }) {
  const [copied, setCopied] = useState(false)
  const timer = useRef<number | undefined>(undefined)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  return (
    <Button
      size="sm"
      variant="ghost"
      aria-label={copied ? 'Copied' : label}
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
        <code>{code}</code>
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

/**
 * A small (?) with one short sentence in a tooltip, for the rare thing that needs explaining. It's a button, so it
 * takes keyboard focus, and the tooltip describes it for screen readers. The tooltip opens on hover, focus or a tap,
 * and sits above the button (below when there's no room), always inside the screen: near the edge of a phone it
 * shifts in rather than being cut off. Closed, it takes no space.
 */
export function Help({ children, label = 'What is this?' }: { children: ReactNode; label?: string }) {
  const id = useId()
  const button = useRef<HTMLButtonElement>(null)
  const tip = useRef<HTMLSpanElement>(null)
  const [open, setOpen] = useState(false)
  const [place, setPlace] = useState<{ left: number; top: number } | null>(null)
  useLayoutEffect(() => {
    if (!open || !button.current || !tip.current) return setPlace(null)
    const b = button.current.getBoundingClientRect()
    const t = tip.current.getBoundingClientRect()
    const margin = 8
    const left = Math.min(Math.max(b.left + b.width / 2 - t.width / 2, margin), window.innerWidth - t.width - margin)
    const above = b.top - t.height - 6
    setPlace({ left: Math.max(left, margin), top: above >= margin ? above : b.bottom + 6 })
  }, [open])
  useEffect(() => {
    if (!open) return
    const close = () => setOpen(false)
    const key = (e: KeyboardEvent) => e.key === 'Escape' && close()
    window.addEventListener('scroll', close, { passive: true, capture: true })
    window.addEventListener('resize', close)
    window.addEventListener('keydown', key)
    return () => {
      window.removeEventListener('scroll', close, { capture: true })
      window.removeEventListener('resize', close)
      window.removeEventListener('keydown', key)
    }
  }, [open])
  return (
    <span className="help" onMouseEnter={() => setOpen(true)} onMouseLeave={() => setOpen(false)}>
      <button
        ref={button}
        type="button"
        className="help-btn"
        aria-label={label}
        aria-describedby={id}
        aria-expanded={open}
        onFocus={() => setOpen(true)}
        onBlur={() => setOpen(false)}
        onClick={() => setOpen((o) => !o)}
      >
        <QuestionIcon size={14} weight="bold" aria-hidden />
      </button>
      <span
        ref={tip}
        role="tooltip"
        id={id}
        className="help-tip"
        data-open={open || undefined}
        style={place ? { left: place.left, top: place.top } : undefined}
      >
        {children}
      </span>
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
  error?: string | null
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
