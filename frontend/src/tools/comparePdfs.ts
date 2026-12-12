/** Two PDFs compared in the browser, the way VisualCI compares documents: pages lined up by what they draw (so an
 * inserted page is one insertion), each changed page rendered and compared pixel by pixel, and its text line by line.
 * pdf.js renders and reads the pages; VisualCI's own code (pdfWasm.ts) fingerprints, aligns and diffs them. */
import { GlobalWorkerOptions, getDocument, type PDFDocumentProxy } from 'pdfjs-dist'
import workerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url'
import { PdfWasm, type DiffResult, type LineChange, type PageOp } from './pdfWasm'

GlobalWorkerOptions.workerSrc = workerUrl

/** Rendering scale: 1.5 is 108 dpi, enough to see a changed character without huge images. */
const SCALE = 1.5

export type ComparedPage = {
  op: PageOp['op']
  /** 1-based page numbers. */
  base?: number
  head?: number
  /** Set for a changed page: the pixel diff (none changed means only the PDF's internals differ). */
  diff?: DiffResult
  text?: LineChange[]
  images?: { base?: string; head?: string; overlay?: string }
}

export type Comparison = {
  identical: boolean
  baseName: string
  headName: string
  basePages: number
  headPages: number
  pages: ComparedPage[]
}

async function pageText(doc: PDFDocumentProxy, n: number): Promise<string> {
  const content = await (await doc.getPage(n)).getTextContent()
  let text = ''
  for (const item of content.items) {
    if (!('str' in item)) continue
    text += item.str
    if (item.hasEOL) text += '\n'
  }
  return text.trim()
}

async function render(doc: PDFDocumentProxy, n: number): Promise<ImageData> {
  const page = await doc.getPage(n)
  const viewport = page.getViewport({ scale: SCALE })
  const canvas = document.createElement('canvas')
  canvas.width = Math.ceil(viewport.width)
  canvas.height = Math.ceil(viewport.height)
  const ctx = canvas.getContext('2d', { willReadFrequently: true })
  if (!ctx) throw new Error('this browser can’t draw on a canvas')
  ctx.fillStyle = '#ffffff'
  ctx.fillRect(0, 0, canvas.width, canvas.height)
  await page.render({ canvas, canvasContext: ctx, viewport }).promise
  return ctx.getImageData(0, 0, canvas.width, canvas.height)
}

function imageUrl(image: ImageData): Promise<string> {
  const canvas = document.createElement('canvas')
  canvas.width = image.width
  canvas.height = image.height
  canvas.getContext('2d')!.putImageData(image, 0, 0)
  return new Promise((resolve, reject) =>
    canvas.toBlob((blob) => (blob ? resolve(URL.createObjectURL(blob)) : reject(new Error('couldn’t draw a page'))), 'image/png'),
  )
}

/** Free a comparison's images. */
export function release(c: Comparison | null) {
  for (const p of c?.pages ?? []) for (const url of Object.values(p.images ?? {})) if (url) URL.revokeObjectURL(url)
}

/** Render one page of a file to an image URL, for an unchanged page someone opens. */
export async function renderPage(file: File, n: number): Promise<string> {
  const task = getDocument({ data: new Uint8Array(await file.arrayBuffer()) })
  try {
    return await imageUrl(await render(await task.promise, n))
  } finally {
    void task.destroy()
  }
}

/** Which of the two files pdf.js couldn't open, named in the message ("notes.pdf isn't a PDF we can read."). */
export class UnreadablePdfs extends Error {
  constructor(readonly files: ('base' | 'head')[], names: string[]) {
    super(names.length === 1 ? `${names[0]} isn't a PDF we can read.` : `${names.join(' and ')} aren't PDFs we can read.`)
  }
}

export async function comparePdfs(
  baseFile: File,
  headFile: File,
  progress: (message: string) => void,
  wasm?: PdfWasm,
): Promise<Comparison> {
  progress('Loading')
  const vci = wasm ?? (await PdfWasm.load())
  const [baseBytes, headBytes] = await Promise.all([baseFile.arrayBuffer(), headFile.arrayBuffer()])
  const baseFp = vci.fingerprint(new Uint8Array(baseBytes))
  const headFp = vci.fingerprint(new Uint8Array(headBytes))
  // pdf.js takes ownership of what it's given, so it gets copies.
  const tasks = [getDocument({ data: new Uint8Array(baseBytes.slice(0)) }), getDocument({ data: new Uint8Array(headBytes.slice(0)) })]
  try {
    const opened = await Promise.allSettled(tasks.map((t) => t.promise))
    const unreadable = (['base', 'head'] as const).filter((_, i) => opened[i].status === 'rejected')
    if (unreadable.length) throw new UnreadablePdfs(unreadable, unreadable.map((f) => (f === 'base' ? baseFile : headFile).name))
    const [base, head] = opened.map((o) => (o as PromiseFulfilledResult<PDFDocumentProxy>).value)
    const summary = { baseName: baseFile.name, headName: headFile.name, basePages: base.numPages, headPages: head.numPages }
    if (baseFp.bytes_sha256 === headFp.bytes_sha256) {
      return { ...summary, identical: true, pages: [] }
    }
    progress('Reading the pages')
    const range = (n: number) => Array.from({ length: n }, (_, i) => i + 1)
    const [baseText, headText] = await Promise.all([
      Promise.all(range(base.numPages).map((n) => pageText(base, n))),
      Promise.all(range(head.numPages).map((n) => pageText(head, n))),
    ])
    // Fingerprints from the PDF's structure; a PDF VisualCI can't parse is lined up by its text instead.
    const keys = (fp: typeof baseFp, text: string[]) => (fp.method !== 'bytes' && fp.pages.length === text.length ? fp.pages : text)
    const ops = vci.align(keys(baseFp, baseText), keys(headFp, headText), baseText, headText)
    const pages: ComparedPage[] = []
    const changed = ops.filter((o) => o.op !== 'unchanged').length
    let done = 0
    for (const o of ops) {
      if (o.op === 'unchanged') {
        pages.push({ op: o.op, base: o.base + 1, head: o.head + 1 })
        continue
      }
      done += 1
      progress(`Comparing page ${done} of ${changed}`)
      if (o.op === 'changed') {
        const [b, h] = await Promise.all([render(base, o.base + 1), render(head, o.head + 1)])
        const { result, overlay } = vci.imageDiff(b, h)
        const text = vci.textDiff(baseText[o.base], headText[o.head])
        if (result.changed_pixels === 0 && !result.size_changed && !text.some((l) => l.tag !== ' ')) {
          // Different inside, the same on the page: not a change anyone would see.
          pages.push({ op: 'unchanged', base: o.base + 1, head: o.head + 1 })
          continue
        }
        const [bu, hu, ou] = await Promise.all([imageUrl(b), imageUrl(h), imageUrl(overlay)])
        pages.push({ op: o.op, base: o.base + 1, head: o.head + 1, diff: result, text, images: { base: bu, head: hu, overlay: ou } })
      } else if (o.op === 'inserted') {
        pages.push({ op: o.op, head: o.head + 1, images: { head: await imageUrl(await render(head, o.head + 1)) } })
      } else {
        pages.push({ op: o.op, base: o.base + 1, images: { base: await imageUrl(await render(base, o.base + 1)) } })
      }
    }
    return { ...summary, identical: pages.every((p) => p.op === 'unchanged') && base.numPages === head.numPages, pages }
  } finally {
    for (const t of tasks) void t.destroy()
  }
}
