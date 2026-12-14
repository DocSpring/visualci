import { useState } from 'react'
import { ArrowsInLineVerticalIcon, ArrowsOutLineVerticalIcon } from '@phosphor-icons/react'
import type { PathChange, SnapshotData, TextLine } from '../api/types'
import { Button, Pill } from './ui'
import { n, plural } from '../lib/format'
import { NEW, OLD } from './PageImages'

/** A run of diff lines with no unchanged lines left out inside it, and how many were left out before it. */
export type Hunk = { lines: TextLine[]; gapBefore: number }

/**
 * Split a text diff into hunks where its line numbers jump (the server leaves out unchanged lines away from changes),
 * and count the unchanged lines after the last one.
 */
export function textHunks(lines: TextLine[], headLines: number): { hunks: Hunk[]; trailing: number } {
  const hunks: Hunk[] = []
  let prevBase = 0
  let prevHead = 0
  for (const line of lines) {
    const gap =
      line.base_line != null ? line.base_line - prevBase - 1 : line.head_line != null ? line.head_line - prevHead - 1 : 0
    if (!hunks.length || gap > 0) hunks.push({ lines: [], gapBefore: Math.max(gap, 0) })
    hunks[hunks.length - 1].lines.push(line)
    prevBase = line.base_line ?? prevBase
    prevHead = line.head_line ?? prevHead
  }
  return { hunks, trailing: lines.length ? Math.max(headLines - prevHead, 0) : 0 }
}

const formatName = { json: 'JSON', html: 'HTML', text: 'Plain text' } as const

/** What the text snapshot shows: the diff, or one whole version as it was. */
type TextView = 'diff' | 'head' | 'base'

type Props = {
  data: SnapshotData
  hunks: Hunk[]
  trailing: number
  full: boolean
  loadingFull: boolean
  onToggleFull: () => void
  active: number
  hunkRef: (i: number, el: HTMLElement | null) => void
}

/** A text, JSON or HTML snapshot's diff: changes by JSON path, then the normalized text with unchanged lines folded. */
export function TextSnapshot({ data, hunks, trailing, full, loadingFull, onToggleFull, active, hunkRef }: Props) {
  const text = data.text!
  const { state } = data.snapshot
  const lines = data.pages[0]?.text_diff ?? []
  const added = lines.filter((l) => l.tag === '+').length
  const removed = lines.filter((l) => l.tag === '-').length
  const isNew = state === 'added'
  const folded = hunks.some((h) => h.gapBefore > 0) || trailing > 0
  const isRemoved = state === 'removed'
  const noChanges = !isNew && !isRemoved && lines.length === 0
  // Each whole version: the server's, else rebuilt from the diff's lines (which hold every line of an added or a
  // removed snapshot).
  const head = isRemoved ? null : (text.head ?? (lines.length ? lines.filter((l) => l.tag !== '-').map((l) => l.text).join('\n') : null))
  const base = isNew ? null : (text.base ?? (lines.length ? lines.filter((l) => l.tag !== '+').map((l) => l.text).join('\n') : null))
  // Which views make sense: a diff only for a changed snapshot; each version only when the snapshot has it (an added
  // one has no baseline, a removed one no new version).
  const views: TextView[] = [
    ...(lines.length > 0 && !isNew && !isRemoved ? (['diff'] as const) : []),
    ...(head != null ? (['head'] as const) : []),
    ...(base != null && !noChanges ? (['base'] as const) : []),
  ]
  const [chosen, setView] = useState<TextView | null>(null)
  // By default: the diff when there is one, else the version there is (unchanged and added: this build; removed: the
  // baseline).
  const view: TextView = chosen && views.includes(chosen) ? chosen : (views[0] ?? 'head')

  return (
    <section className="text-snap" aria-label="Text diff">
      <div className="text-snap-head">
        <Pill tone="info">{formatName[text.format]}</Pill>
        <span className="mono muted">
          {isNew || text.base_lines === text.head_lines
            ? plural(text.head_lines, 'line')
            : `${n(text.base_lines)} → ${plural(text.head_lines, 'line')}`}
        </span>
        {!isNew && (added > 0 || removed > 0) && (
          <span className="mono text-snap-counts">
            {added > 0 && <span className="td-add">+{added}</span>}
            {removed > 0 && <span className="td-del">−{removed}</span>}
          </span>
        )}
        {views.length > 1 && (
          <span className="seg seg-sm text-snap-views" role="radiogroup" aria-label="View">
            {views.map((v) => (
              <button key={v} type="button" role="radio" aria-checked={view === v} className="seg-btn" onClick={() => setView(v)}>
                {v === 'diff' ? 'Diff' : v === 'head' ? NEW : OLD}
              </button>
            ))}
          </span>
        )}
        {view === 'diff' && !isNew && lines.length > 0 && (full || folded) && (
          <Button size="sm" variant="ghost" loading={loadingFull} onClick={onToggleFull} className="text-snap-toggle">
            {full ? <ArrowsInLineVerticalIcon size={14} /> : <ArrowsOutLineVerticalIcon size={14} />}
            {full ? 'Fold unchanged lines' : 'Show every line'}
          </Button>
        )}
      </div>

      {text.note && (
        <p className="notice" data-tone="accent">
          {text.note}
        </p>
      )}

      {text.json_changes.length > 0 && <JsonChanges changes={text.json_changes} truncated={text.json_changes_truncated} />}

      {view !== 'diff' && (view === 'base' ? base : head) == null ? (
        <p className="notice">This version's text isn't available.</p>
      ) : view !== 'diff' ? (
        <WholeText
          text={(view === 'base' ? base : head) ?? ''}
          base={view === 'base'}
          label={
            view === 'base'
              ? state === 'removed'
                ? 'Baseline: removed in this build'
                : 'Baseline at that time'
              : noChanges
                ? undefined
                : NEW
          }
        />
      ) : (
        <div className="tdiff" data-new={isNew || undefined}>
          {isNew && <p className="tdiff-banner muted">New snapshot</p>}
          {hunks.map((h, i) => (
            <div key={i}>
              {h.gapBefore > 0 && <Fold count={h.gapBefore} onClick={onToggleFull} />}
              <div
                className="tdiff-hunk"
                data-index={i}
                data-active={(i === active && hunks.length > 1) || undefined}
                ref={(el) => hunkRef(i, el)}
              >
                {h.lines.map((l, j) => (
                  <Line key={j} line={l} plain={isNew} />
                ))}
              </div>
            </div>
          ))}
          {trailing > 0 && !isNew && <Fold count={trailing} onClick={onToggleFull} />}
        </div>
      )}
    </section>
  )
}

function Line({ line: l, plain }: { line: TextLine; plain: boolean }) {
  const tag = plain || l.tag === ' ' ? 'ctx' : l.tag === '+' ? 'add' : 'del'
  return (
    <div className="td-line" data-tag={tag}>
      <span className="td-num" aria-hidden>
        {plain ? '' : (l.base_line ?? '')}
      </span>
      <span className="td-num" aria-hidden>
        {l.head_line ?? ''}
      </span>
      <span className="td-gutter" aria-hidden>
        {tag === 'add' ? '+' : tag === 'del' ? '−' : ' '}
      </span>
      <span className="td-text">
        {tag === 'add' && <span className="sr-only">Added: </span>}
        {tag === 'del' && <span className="sr-only">Removed: </span>}
        {l.text || ' '}
      </span>
    </div>
  )
}

function Fold({ count, onClick }: { count: number; onClick: () => void }) {
  return (
    <button type="button" className="td-fold mono" onClick={onClick}>
      ⋯ {plural(count, 'unchanged line')}
    </button>
  )
}

function JsonChanges({ changes, truncated }: { changes: PathChange[]; truncated: boolean }) {
  const [all, setAll] = useState(false)
  const shown = all ? changes : changes.slice(0, 12)
  return (
    <section className="json-changes">
      <h2>
        Changed paths <span className="muted mono">{truncated ? `${changes.length}+` : changes.length}</span>
      </h2>
      <ul>
        {shown.map((c, i) => (
          <li key={i} data-op={c.op}>
            <code className="jc-path">{c.path}</code>
            {c.op === 'changed' && (
              <span className="jc-values mono">
                <span className="td-del">{c.before}</span>
                <span className="muted" aria-label="changed to">
                  {' → '}
                </span>
                <span className="td-add">{c.after}</span>
              </span>
            )}
            {c.op === 'added' && (
              <span className="jc-values mono">
                <span className="muted">added </span>
                <span className="td-add">{c.after}</span>
              </span>
            )}
            {c.op === 'removed' && (
              <span className="jc-values mono">
                <span className="muted">removed </span>
                <span className="td-del">{c.before}</span>
              </span>
            )}
          </li>
        ))}
      </ul>
      {changes.length > shown.length && (
        <Button size="sm" variant="ghost" onClick={() => setAll(true)}>
          Show all {changes.length}
        </Button>
      )}
      {truncated && all && <p className="muted jc-more">The first {changes.length} changes; the diff below has the rest.</p>}
    </section>
  )
}

/** One whole version of a text snapshot, normalized as it was compared, with line numbers. */
/** One version's whole text; `label` names the version, and an unchanged snapshot's (one version) needs none. */
function WholeText({ text, label, base }: { text: string; label?: string; base?: boolean }) {
  const lines = text.split('\n')
  if (lines.length > 1 && lines[lines.length - 1] === '') lines.pop()
  return (
    <div className="tdiff tdiff-whole">
      {label && (
        <p className="tdiff-banner muted" data-side={base ? 'base' : undefined}>
          {label}
        </p>
      )}
      {lines.map((l, i) => (
        // One version, so one line number (a diff's two columns would leave one empty)
        <div key={i} className="td-line" data-tag="ctx">
          <span className="td-num" aria-hidden>
            {i + 1}
          </span>
          <span className="td-gutter" aria-hidden>
            {' '}
          </span>
          <span className="td-text">{l || ' '}</span>
        </div>
      ))}
    </div>
  )
}
