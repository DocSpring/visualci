// Link-preview images (og:image), one per page, made at build time from the page's title and front matter: 1200×630
// PNGs in the site's light theme, written to dist/og/<path>.png. Satori lays the card out as SVG and resvg draws it,
// both in Node, so the prerender needs no browser. The fonts are Geist's static WOFF files (Satori reads WOFF, not
// the WOFF2 the site serves).
import { readFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { extname } from 'node:path'
import satori from 'satori'
import { Resvg } from '@resvg/resvg-js'

const require = createRequire(import.meta.url)
const font = (weight) => readFile(require.resolve(`@fontsource/geist/files/geist-latin-${weight}-normal.woff`))
const fonts = Promise.all(
  [400, 500, 700].map(async (weight) => ({ name: 'Geist', data: await font(weight), weight, style: 'normal' })),
)

export const OG_WIDTH = 1200
export const OG_HEIGHT = 630

// The site's light theme (src/styles/tokens.css), as hex: resvg reads no oklch().
const PAPER = '#f8f9fc'
const INK = '#16181d'
const MUTED = '#5c6370'
const RULE = '#e3e6ec'
const ACCENT = '#2b4fd8'

/** A Satori element: the same shape as React's, without JSX. */
const h = (type, style, ...children) => ({ type, props: { style, children: children.flat().filter((c) => c != null) } })

// The mark, from public/favicon.svg: an outlined page with a filled one in front of it.
const mark = {
  type: 'svg',
  props: {
    width: 44,
    height: 44,
    viewBox: '5 5 22 22',
    children: [
      { type: 'rect', props: { x: 7, y: 6, width: 11, height: 15, rx: 1.5, fill: 'none', stroke: INK, 'stroke-width': 2 } },
      { type: 'rect', props: { x: 14, y: 11, width: 11, height: 15, rx: 1.5, fill: ACCENT, stroke: ACCENT, 'stroke-width': 2 } },
    ],
  },
}

/** Long titles get a smaller size, so the longest post title still fits in four lines. */
function titleSize(title, narrow) {
  const n = title.length
  if (n <= 36) return narrow ? 60 : 68
  if (n <= 64) return narrow ? 50 : 58
  return narrow ? 42 : 48
}

const dataUri = async (file) => {
  const type = extname(file).toLowerCase() === '.png' ? 'image/png' : 'image/jpeg'
  return `data:${type};base64,${(await readFile(file)).toString('base64')}`
}

/**
 * The card for one page, as a PNG.
 * - `section`: the word beside the mark ("Blog", "Docs"), or none.
 * - `title`: the page's title.
 * - `line`: the line under it (a post's date and author, a docs page's description).
 * - `image`: a PNG or JPG on disk (a post's `image`), shown cropped in the page shape on the right.
 */
export async function ogPng({ section = null, title, line = null, image = null }) {
  const narrow = !!image
  const left = h(
    'div',
    { display: 'flex', flexDirection: 'column', width: narrow ? 640 : 760, height: '100%', padding: '72px 0 0 72px' },
    h(
      'div',
      { display: 'flex', alignItems: 'center', gap: 14 },
      mark,
      h('div', { fontSize: 34, fontWeight: 500, color: INK, letterSpacing: -0.5 }, 'VisualCI'),
      section ? h('div', { fontSize: 34, fontWeight: 400, color: MUTED, marginLeft: 4 }, section) : null,
    ),
    h(
      'div',
      { display: 'flex', fontSize: titleSize(title, narrow), fontWeight: 700, color: INK, lineHeight: 1.1, letterSpacing: -1.5, marginTop: 56 },
      title,
    ),
    line
      ? h('div', { display: 'block', fontSize: 28, color: MUTED, lineHeight: 1.4, marginTop: 28, lineClamp: 3 }, line)
      : null,
  )
  // The right side: the landing page's two pages, as in public/og.png. With an image, the front page holds it.
  const back = h('div', {
    position: 'absolute',
    left: narrow ? 760 : 960,
    top: 150,
    width: 340,
    height: 340,
    border: `40px solid ${RULE}`,
    borderRadius: 48,
  })
  const front = image
    ? h(
        'div',
        {
          position: 'absolute',
          left: 830,
          top: 230,
          width: 400,
          height: 350,
          display: 'flex',
          borderRadius: 28,
          border: `10px solid ${ACCENT}`,
          background: '#ffffff',
          overflow: 'hidden',
        },
        { type: 'img', props: { src: await dataUri(image), width: 380, height: 330, style: { objectFit: 'cover', objectPosition: 'top left' } } },
      )
    : h('div', { position: 'absolute', left: 1105, top: 252, width: 300, height: 346, borderRadius: 48, background: ACCENT })
  const svg = await satori(
    h(
      'div',
      { display: 'flex', position: 'relative', width: OG_WIDTH, height: OG_HEIGHT, background: PAPER, fontFamily: 'Geist', overflow: 'hidden' },
      back,
      front,
      left,
      h('div', { position: 'absolute', left: 0, bottom: 0, width: OG_WIDTH, height: 12, background: ACCENT }),
    ),
    { width: OG_WIDTH, height: OG_HEIGHT, fonts: await fonts },
  )
  return new Resvg(svg, { fitTo: { mode: 'width', value: OG_WIDTH } }).render().asPng()
}
