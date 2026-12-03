/** VisualCI's comparison code (crates/visualci-wasm) in the browser: PDF fingerprints, page alignment, image and text
 * diffs, exactly as the server computes them. The module speaks plain C: bytes in its memory, JSON answers. */

export type PdfFingerprint = { method: 'drawn' | 'bytes'; document: string; bytes_sha256: string; pages: string[]; error?: string }
export type PageOp =
  | { op: 'unchanged'; base: number; head: number }
  | { op: 'changed'; base: number; head: number }
  | { op: 'inserted'; head: number }
  | { op: 'removed'; base: number }
export type DiffResult = {
  width: number
  height: number
  size_changed: boolean
  changed_pixels: number
  changed_fraction: number
  regions: { x: number; y: number; width: number; height: number }[]
}
export type LineChange = { tag: '+' | '-' | ' '; text: string; base_line: number | null; head_line: number | null }

type Exports = {
  memory: WebAssembly.Memory
  alloc(len: number): number
  dealloc(ptr: number, len: number): void
  result_ptr(): number
  result_len(): number
  overlay_ptr(): number
  overlay_len(): number
  pdf_fingerprint(ptr: number, len: number): number
  align_pages(ptr: number, len: number): number
  text_diff(ptr: number, len: number): number
  image_diff(b: number, bw: number, bh: number, h: number, hw: number, hh: number, threshold: number, aa: number): number
}

export class PdfWasm {
  private constructor(private x: Exports) {}

  static async load(url = '/visualci-pdf.wasm'): Promise<PdfWasm> {
    const response = await fetch(url)
    if (!response.ok) throw new Error(`couldn't load VisualCI's comparison code (HTTP ${response.status})`)
    const { instance } = await WebAssembly.instantiate(await response.arrayBuffer(), {})
    return new PdfWasm(instance.exports as unknown as Exports)
  }

  /** Copy bytes into the module; free them with `free`. */
  private put(bytes: Uint8Array): [number, number] {
    const ptr = this.x.alloc(bytes.length)
    new Uint8Array(this.x.memory.buffer, ptr, bytes.length).set(bytes)
    return [ptr, bytes.length]
  }

  private free([ptr, len]: [number, number]) {
    this.x.dealloc(ptr, len)
  }

  private answer<T>(): T {
    const bytes = new Uint8Array(this.x.memory.buffer, this.x.result_ptr(), this.x.result_len())
    const value = JSON.parse(new TextDecoder().decode(bytes)) as T & { error?: string }
    if (value && typeof value === 'object' && !Array.isArray(value) && typeof value.error === 'string' && !('method' in value)) {
      throw new Error(value.error)
    }
    return value
  }

  private withJson<T>(fn: (ptr: number, len: number) => number, input: unknown): T {
    const buf = this.put(new TextEncoder().encode(JSON.stringify(input)))
    try {
      fn(buf[0], buf[1])
      return this.answer<T>()
    } finally {
      this.free(buf)
    }
  }

  fingerprint(pdf: Uint8Array): PdfFingerprint {
    const buf = this.put(pdf)
    try {
      this.x.pdf_fingerprint(buf[0], buf[1])
      return this.answer<PdfFingerprint>()
    } finally {
      this.free(buf)
    }
  }

  align(base: string[], head: string[], baseText?: string[], headText?: string[]): PageOp[] {
    return this.withJson((p, l) => this.x.align_pages(p, l), { base, head, base_text: baseText, head_text: headText })
  }

  textDiff(base: string, head: string): LineChange[] {
    return this.withJson((p, l) => this.x.text_diff(p, l), { base, head })
  }

  /** Exact comparison, as VisualCI does for documents. Returns the result and the overlay (head faded, changes red). */
  imageDiff(base: ImageData, head: ImageData): { result: DiffResult; overlay: ImageData } {
    const b = this.put(new Uint8Array(base.data.buffer, base.data.byteOffset, base.data.byteLength))
    const h = this.put(new Uint8Array(head.data.buffer, head.data.byteOffset, head.data.byteLength))
    try {
      this.x.image_diff(b[0], base.width, base.height, h[0], head.width, head.height, 0, 0)
      const result = this.answer<DiffResult>()
      const pixels = new Uint8ClampedArray(this.x.overlay_len())
      pixels.set(new Uint8ClampedArray(this.x.memory.buffer, this.x.overlay_ptr(), this.x.overlay_len()))
      return { result, overlay: new ImageData(pixels, result.width, result.height) }
    } finally {
      this.free(b)
      this.free(h)
    }
  }
}
