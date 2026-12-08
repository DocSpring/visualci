/**
 * Paper sizes, for a page whose size changed: "Letter → A4" says more than "1190×1540 → 1157×1637". A document's pages
 * are drawn at a whole number of dpi (the project's, 36 to 600), so a page is a paper size when some dpi draws that
 * paper at the page's pixels, to within a pixel; the two pages of a pair are drawn at the same dpi.
 */

type Size = [number, number]

/** In points (1/72 inch), portrait. */
const PAPERS: [string, number, number][] = [
  ['Letter', 612, 792],
  ['Legal', 612, 1008],
  ['Tabloid', 792, 1224],
  ['A3', 842, 1191],
  ['A4', 595, 842],
  ['A5', 420, 595],
]

const near = (px: number, pt: number, dpi: number) => Math.abs((pt * dpi) / 72 - px) <= 1

/** The paper a page of `size` pixels is at `dpi`, in either orientation ("A4 landscape"), or undefined. */
function paperAt([w, h]: Size, dpi: number): string | undefined {
  for (const [name, pw, ph] of PAPERS) {
    if (near(w, pw, dpi) && near(h, ph, dpi)) return name
    if (near(w, ph, dpi) && near(h, pw, dpi)) return `${name} landscape`
  }
  return undefined
}

/** "Letter → A4" when one dpi draws both pages as paper sizes, else "1190×1540 → 1157×1637 px". */
export function sizeChange(base: Size, head: Size): string {
  for (let dpi = 36; dpi <= 600; dpi++) {
    const from = paperAt(base, dpi)
    const to = from && paperAt(head, dpi)
    if (from && to) return `${from} → ${to}`
  }
  return `${base[0]}×${base[1]} → ${head[0]}×${head[1]} px`
}
