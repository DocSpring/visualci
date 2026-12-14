/** visualci.com's "Compare two PDFs" tool: two files in, the pages that changed out, all in the browser. Mounted on
 * /tools/compare-pdfs/ by docs-client.tsx; the page's text around it is content/pages/tools/compare-pdfs.md. */
import { useEffect, useRef, useState, type ReactNode } from 'react'
import { SliderStage } from '../components/SliderStage'
import { FilePdfIcon } from '@phosphor-icons/react'
import { Button, Pill } from '../components/ui'
import { UnreadablePdfs, comparePdfs, release, renderPage, type ComparedPage, type Comparison } from './comparePdfs'
import type { LineChange } from './pdfWasm'

const MODES = [
  ['side', 'Side by side'],
  ['diff', 'Diff'],
  ['slider', 'Slider'],
] as const
type Mode = (typeof MODES)[number][0]

function FilePicker({ label, file, invalid, onFile }: { label: string; file: File | null; invalid: boolean; onFile: (f: File) => void }) {
  const input = useRef<HTMLInputElement>(null)
  const [over, setOver] = useState(false)
  return (
    <label
      className="pdf-drop"
      data-over={over || undefined}
      data-filled={file ? true : undefined}
      data-invalid={invalid || undefined}
      onDragOver={(e) => {
        e.preventDefault()
        setOver(true)
      }}
      onDragLeave={() => setOver(false)}
      onDrop={(e) => {
        e.preventDefault()
        setOver(false)
        const f = e.dataTransfer.files[0]
        if (f) onFile(f)
      }}
    >
      <input
        ref={input}
        type="file"
        accept="application/pdf,.pdf"
        className="sr-only"
        onChange={(e) => {
          const f = e.target.files?.[0]
          if (f) onFile(f)
        }}
      />
      <FilePdfIcon size={28} aria-hidden />
      <strong>{label}</strong>
      <span className="muted">{file ? file.name : 'Drop a PDF here, or choose one'}</span>
    </label>
  )
}

function opLabel(p: ComparedPage) {
  if (p.op === 'inserted') return `New page ${p.head}`
  if (p.op === 'removed') return `Old page ${p.base}`
  return p.base === p.head ? `Page ${p.head}` : `Page ${p.base} → ${p.head}`
}

function percent(fraction: number) {
  const p = fraction * 100
  return p >= 1 ? `${p.toFixed(1)}%` : p >= 0.01 ? `${p.toFixed(2)}%` : '<0.01%'
}

/** A page's image, captioned when two show side by side or one is a diff. A page added, removed or unchanged has no
 * caption: its heading's badge, or its list, already says so. */
function Frame({ label, tone, children }: { label?: string; tone?: string; children: ReactNode }) {
  return (
    <figure className="frame">
      {label && (
        <figcaption>
          <span className="frame-label" data-tone={tone}>
            {label}
          </span>
        </figcaption>
      )}
      {children}
    </figure>
  )
}

function Shot({ src, alt }: { src?: string; alt: string }) {
  return src ? (
    <span className="shot">
      <img src={src} alt={alt} draggable={false} />
    </span>
  ) : (
    // unshot: every page drawn has its image (a page that can't be drawn fails the comparison), so this never shows
    <div className="missing">Not in this file.</div>
  )
}

function Slider({ base, head }: { base: string; head: string }) {
  return (
    <div className="frames frames-one">
      <Frame label="Old | new" tone="accent">
        <SliderStage
          // unshot: the slider's aria-label, which only a screen reader reads
          label="Divider between the old and new page"
          base={<img src={base} alt="Old page" className="slider-img" draggable={false} />}
          head={<img src={head} alt="New page" className="slider-img" draggable={false} />}
        />
      </Frame>
    </div>
  )
}

function TextChanges({ lines }: { lines: LineChange[] }) {
  if (!lines.some((l) => l.tag !== ' ')) return null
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

function ChangedPage({ page: p, mode }: { page: ComparedPage; mode: Mode }) {
  const i = p.images ?? {}
  let images: ReactNode
  if (p.op === 'inserted') {
    images = (
      <div className="frames frames-one">
        <Frame>
          <Shot src={i.head} alt={`New page ${p.head}`} />
        </Frame>
      </div>
    )
  } else if (p.op === 'removed') {
    images = (
      <div className="frames frames-one">
        <Frame>
          <Shot src={i.base} alt={`Old page ${p.base}`} />
        </Frame>
      </div>
    )
  } else if (mode === 'diff') {
    images = (
      <div className="frames frames-one">
        <Frame label="Diff" tone="changed">
          <Shot src={i.overlay} alt={`What changed on page ${p.head}`} />
        </Frame>
      </div>
    )
  } else if (mode === 'slider' && i.base && i.head) {
    images = <Slider base={i.base} head={i.head} />
  } else {
    images = (
      <div className="frames">
        <Frame label="Old">
          <Shot src={i.base} alt={`Old page ${p.base}`} />
        </Frame>
        <Frame label="New" tone="accent">
          <Shot src={i.head} alt={`New page ${p.head}`} />
        </Frame>
      </div>
    )
  }
  return (
    <section className="pdf-page">
      <h3>
        {opLabel(p)}{' '}
        {p.diff && (
          <Pill tone="changed">
            {p.diff.size_changed ? 'page size changed' : `${percent(p.diff.changed_fraction)} of pixels`}
          </Pill>
        )}
        {p.op === 'inserted' && <Pill tone="added">added</Pill>}
        {p.op === 'removed' && <Pill tone="removed">removed</Pill>}
      </h3>
      {images}
      {p.text && <TextChanges lines={p.text} />}
    </section>
  )
}

function UnchangedPages({ pages, headFile }: { pages: ComparedPage[]; headFile: File }) {
  const [open, setOpen] = useState<Record<number, string>>({})
  if (!pages.length) return null
  return (
    <details className="pdf-unchanged">
      <summary>
        {pages.length === 1 ? '1 page unchanged' : `${pages.length} pages unchanged`}
      </summary>
      <ul>
        {pages.map((p) => (
          <li key={p.head}>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={async () => {
                if (open[p.head!]) return
                const url = await renderPage(headFile, p.head!)
                setOpen((o) => ({ ...o, [p.head!]: url }))
              }}
            >
              {opLabel(p)}
            </button>
            {open[p.head!] && (
              <div className="frames frames-one">
                <Frame>
                  <Shot src={open[p.head!]} alt={`Page ${p.head}`} />
                </Frame>
              </div>
            )}
          </li>
        ))}
      </ul>
    </details>
  )
}

const pageCount = (n: number) => `${n} ${n === 1 ? 'page' : 'pages'}`

function Summary({ c }: { c: Comparison }) {
  if (c.identical && !c.pages.length) return <p className="notice">The two files are the same, byte for byte.</p>
  if (c.identical) return <p className="notice">Every page looks the same. The files differ only inside (their metadata or how they're built).</p>
  const count = (op: ComparedPage['op']) => c.pages.filter((p) => p.op === op).length
  const parts = (
    [
      [count('changed'), 'changed'],
      [count('inserted'), 'added'],
      [count('removed'), 'removed'],
      [count('unchanged'), 'unchanged'],
    ] as const
  )
    .filter(([n]) => n)
    .map(([n, word]) => `${pageCount(n)} ${word}`)
  return (
    <p className="notice" data-tone="accent">
      {parts.join(', ')}.
      {c.basePages !== c.headPages && ` Old has ${pageCount(c.basePages)}, new has ${c.headPages}.`}
    </p>
  )
}

export function ComparePdfs() {
  const [base, setBase] = useState<File | null>(null)
  const [head, setHead] = useState<File | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  // The message, and which files it's about (their boxes in the error colour)
  const [error, setError] = useState<{ message: string; files: ('base' | 'head')[] } | null>(null)
  const [result, setResult] = useState<Comparison | null>(null)
  const [mode, setMode] = useState<Mode>('side')
  useEffect(() => () => release(result), [result])

  const run = async () => {
    if (!base || !head) return
    setError(null)
    setResult(null)
    try {
      setResult(await comparePdfs(base, head, setBusy))
    } catch (e) {
      if (e instanceof UnreadablePdfs) setError({ message: e.message, files: e.files })
      else setError({ message: `Couldn’t compare them: ${e instanceof Error ? e.message : String(e)}`, files: [] })
    } finally {
      setBusy(null)
    }
  }

  // A new file clears the last error with the box it marked
  const pick = (set: (f: File) => void) => (f: File) => {
    set(f)
    setError(null)
  }
  const changed = result?.pages.filter((p) => p.op !== 'unchanged') ?? []
  return (
    <div className="pdf-compare">
      <div className="pdf-drops">
        <FilePicker label="Old PDF" file={base} invalid={!!error?.files.includes('base')} onFile={pick(setBase)} />
        <FilePicker label="New PDF" file={head} invalid={!!error?.files.includes('head')} onFile={pick(setHead)} />
      </div>
      <div className="pdf-compare-actions">
        <Button variant="primary" disabled={!base || !head} loading={!!busy} onClick={() => void run()}>
          {busy ?? 'Compare'}
        </Button>
        <span className="muted">Nothing is uploaded: both files stay in your browser.</span>
      </div>
      {error && (
        <p className="field-error" role="alert">
          {error.message}
        </p>
      )}
      {result && (
        <div className="pdf-results">
          <Summary c={result} />
          {changed.some((p) => p.op === 'changed') && (
            <div className="seg seg-sm" role="radiogroup" aria-label="Show">
              {MODES.map(([m, label]) => (
                <button key={m} type="button" role="radio" aria-checked={mode === m} className="seg-btn" onClick={() => setMode(m)}>
                  {label}
                </button>
              ))}
            </div>
          )}
          {changed.map((p, i) => (
            <ChangedPage key={i} page={p} mode={mode} />
          ))}
          {head && <UnchangedPages pages={result.pages.filter((p) => p.op === 'unchanged')} headFile={head} />}
        </div>
      )}
    </div>
  )
}
