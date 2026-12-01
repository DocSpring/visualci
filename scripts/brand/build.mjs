// Builds VisualCI's brand images: icons, wordmarks, social avatars, banners and the Open Graph card.
//
//   cd scripts/brand && pnpm install && node build.mjs [out-dir]
//
// The mark is server/frontend/favicon/master.svg (two page outlines). Text is drawn as outlines of Geist SemiBold,
// so the SVGs look the same everywhere. PNGs are rendered by headless Chromium (Playwright).
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import opentype from 'opentype.js'
import { chromium } from 'playwright'

const here = path.dirname(fileURLToPath(import.meta.url))
const geistDir = path.join(path.join(here, 'node_modules/geist'), 'dist/fonts/geist-sans')
const out = path.resolve(process.argv[2] ?? path.join(here, 'out'))

// Brand colours. BLUE is the logo tile (favicon settings.json); the rest are the site's tokens
// (server/frontend/src/styles.css) as sRGB hex.
const C = {
  blue: '#2b4fd8',
  white: '#ffffff',
  ink: '#16191f', // --color-ink, light theme
  inkDark: '#eef0f3', // --color-ink, dark theme
  paper: '#f9fafb', // --color-paper, light
  paperDark: '#0f1114', // --color-paper, dark
  muted: '#5f6571', // --color-muted, light
  mutedDark: '#a3a8b1',
  rule: '#e3e6ea',
  ruleDark: '#2a2e35',
}

const font = opentype.parse((await readFile(path.join(geistDir, 'Geist-SemiBold.ttf'))).buffer)

// The mark in master.svg coordinates: content spans x 6..26, y 5..27 (with the 2-unit stroke).
// back: the outlined page; front: the filled page on top.
function mark({ back, front, frontFill, x = 0, y = 0, scale = 1 }) {
  return `<g transform="translate(${x} ${y}) scale(${scale}) translate(-6 -5)">` +
    `<rect x="7" y="6" width="11" height="15" rx="1.5" fill="none" stroke="${back}" stroke-width="2"/>` +
    `<rect x="14" y="11" width="11" height="15" rx="1.5" fill="${frontFill}" stroke="${front}" stroke-width="2"/></g>`
}
const MARK_W = 20
const MARK_H = 22

function textPath(text, x, baseline, size, fill) {
  const p = font.getPath(text, x, baseline, size, { kerning: true, letterSpacing: -0.02 })
  return `<path d="${p.toPathData(2)}" fill="${fill}"/>`
}
function textWidth(text, size) {
  const p = font.getPath(text, 0, 0, size, { kerning: true, letterSpacing: -0.02 })
  const b = p.getBoundingBox()
  return b.x2
}
const svg = (w, h, body) =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">${body}</svg>\n`

// Square app icon: white pages on the blue tile. radius: 0 for sites that round corners themselves.
function icon({ size = 512, radius = 0, pad = 0.2 }) {
  const inner = size * (1 - pad * 2)
  const scale = inner / MARK_H
  const x = (size - MARK_W * scale) / 2
  const y = (size - MARK_H * scale) / 2
  return svg(size, size,
    `<rect width="${size}" height="${size}" rx="${size * radius}" fill="${C.blue}"/>` +
    mark({ back: C.white, front: C.white, frontFill: C.blue, x, y, scale }))
}

// Wordmark: mark plus "VisualCI", as on the site (20px mark, 16px text, 8px gap).
function wordmark({ theme }) {
  const H = 128
  const textSize = 88
  const scale = H / MARK_H * 0.86
  const markW = MARK_W * scale
  const markH = MARK_H * scale
  const gap = textSize * 0.42
  const tw = textWidth('VisualCI', textSize)
  const w = Math.ceil(markW + gap + tw + 2)
  const capH = font.tables.os2.sCapHeight / font.unitsPerEm * textSize
  const baseline = H / 2 + capH / 2
  const colors = {
    light: { back: C.ink, front: C.blue, fill: C.blue, text: C.ink },
    dark: { back: C.inkDark, front: C.blue, fill: C.blue, text: C.inkDark },
    white: { back: C.white, front: C.white, fill: 'none', text: C.white },
  }[theme]
  return svg(w, H,
    mark({ back: colors.back, front: colors.front, frontFill: colors.fill, x: 0, y: (H - markH) / 2, scale }) +
    textPath('VisualCI', markW + gap, baseline, textSize, colors.text))
}

// The mark alone on a transparent background.
function markOnly({ theme, size = 512 }) {
  const scale = size / MARK_H
  const x = (size - MARK_W * scale) / 2
  const back = theme === 'dark' ? C.inkDark : C.ink
  return svg(size, size, mark({ back, front: C.blue, frontFill: C.blue, x, y: 0, scale }))
}

const svgs = {
  'visualci-icon.svg': icon({ radius: 0, pad: 0.18 }),
  'visualci-icon-rounded.svg': icon({ radius: 0.225, pad: 0.18 }),
  'visualci-icon-padded.svg': icon({ radius: 0, pad: 0.27 }),
  'visualci-mark-light.svg': markOnly({ theme: 'light' }),
  'visualci-mark-dark.svg': markOnly({ theme: 'dark' }),
  'visualci-wordmark-light.svg': wordmark({ theme: 'light' }),
  'visualci-wordmark-dark.svg': wordmark({ theme: 'dark' }),
  'visualci-wordmark-white.svg': wordmark({ theme: 'white' }),
}

await mkdir(out, { recursive: true })
for (const [name, body] of Object.entries(svgs)) await writeFile(path.join(out, name), body)

// PNG renders: [file, source svg, width, height, background]
const pngs = [
  ['visualci-icon-1024.png', 'visualci-icon.svg', 1024, 1024],
  ['visualci-icon-512.png', 'visualci-icon.svg', 512, 512],
  ['visualci-icon-400.png', 'visualci-icon.svg', 400, 400],
  ['visualci-icon-128.png', 'visualci-icon.svg', 128, 128],
  ['visualci-icon-rounded-512.png', 'visualci-icon-rounded.svg', 512, 512],
  ['visualci-icon-padded-1024.png', 'visualci-icon-padded.svg', 1024, 1024],
  ['visualci-icon-padded-400.png', 'visualci-icon-padded.svg', 400, 400],
  ['producthunt-thumbnail-240.png', 'visualci-icon.svg', 240, 240],
  ['visualci-mark-light-512.png', 'visualci-mark-light.svg', 512, 512],
  ['visualci-mark-dark-512.png', 'visualci-mark-dark.svg', 512, 512],
]
for (const theme of ['light', 'dark', 'white']) {
  const name = `visualci-wordmark-${theme}.svg`
  const w = Number(svgs[name].match(/width="(\d+)"/)[1])
  for (const h of [128, 256, 512]) pngs.push([`visualci-wordmark-${theme}-${h}h.png`, name, Math.round(w * h / 128), h])
}
// Stripe wants a logo under 512 KB with some padding; a white-background wordmark reads best on its receipts.
pngs.push(['stripe-logo-wordmark-light-padded.png', 'visualci-wordmark-light.svg', 0, 0, 'stripe'])

const browser = await chromium.launch()
const page = await browser.newPage({ deviceScaleFactor: 1 })
for (const [file, src, w, h, mode] of pngs) {
  const body = svgs[src]
  if (mode === 'stripe') {
    const sw = Number(body.match(/width="(\d+)"/)[1])
    const W = 1200
    const H = 400
    const logoH = 160
    const logoW = sw * logoH / 128
    await page.setViewportSize({ width: W, height: H })
    await page.setContent(`<body style="margin:0;background:#fff;display:grid;place-items:center;height:${H}px">` +
      body.replace(/width="\d+" height="\d+"/, `width="${logoW}" height="${logoH}"`) + '</body>')
    await page.screenshot({ path: path.join(out, file), omitBackground: false })
    continue
  }
  await page.setViewportSize({ width: w, height: h })
  await page.setContent(`<body style="margin:0">${body.replace(/width="\d+" height="\d+"/, `width="${w}" height="${h}"`)}</body>`)
  await page.screenshot({ path: path.join(out, file), omitBackground: true })
}

// Social images: HTML with the site's tokens and Geist.
// Embedded as data URLs: a page made with setContent can't load file:// fonts.
const fontFace = (await Promise.all(['Regular', 'Medium', 'SemiBold'].map(async (w, i) => {
  const b64 = (await readFile(path.join(geistDir, `Geist-${w}.ttf`))).toString('base64')
  return `@font-face{font-family:Geist;font-weight:${[400, 500, 600][i]};src:url(data:font/ttf;base64,${b64}) format('truetype')}`
}))).join('')

const HEADLINE = 'Visual and snapshot testing for AI agents'
const SUBLINE = 'PDFs, screenshots and snapshot tests. Your agent reviews each change over MCP.'

function socialHtml({ w, h, theme, layout }) {
  const dark = theme === 'dark'
  const t = {
    paper: dark ? C.paperDark : C.paper,
    ink: dark ? C.inkDark : C.ink,
    muted: dark ? C.mutedDark : C.muted,
    rule: dark ? C.ruleDark : C.rule,
  }
  const wm = (dark ? svgs['visualci-wordmark-dark.svg'] : svgs['visualci-wordmark-light.svg'])
  // A big outlined mark bleeding off the right edge.
  const bigH = 630 * 1.15
  const bigScale = bigH / MARK_H
  const bleed = svg(MARK_W * bigScale, bigH,
    mark({ back: t.rule, front: C.blue, frontFill: C.blue, x: 0, y: 0, scale: bigScale }))
  const L = layout
  return `<!doctype html><html><head><style>${fontFace}
    :root{--paper:${t.paper};--ink:${t.ink};--muted:${t.muted};--blue:${C.blue}}
    *{box-sizing:border-box;margin:0}
    body{width:${w}px;height:${h}px;background:var(--paper);font-family:Geist;color:var(--ink);position:relative;overflow:hidden}
    .bleed{position:absolute;right:${L.bleedRight}px;top:${L.bleedTop}px;opacity:${L.bleedOpacity ?? 1}}
    .bleed svg{width:${MARK_W * bigScale * L.bleedScale}px;height:${bigH * L.bleedScale}px}
    .text{position:absolute;left:${L.left}px;top:${L.top}px;width:${L.textW}px;${L.align === 'right' ? 'text-align:right;' : ''}}
    .wm svg{height:${L.wmH}px;width:auto;display:block;${L.align === 'right' ? 'margin-left:auto;' : ''}}
    h1{font-weight:600;font-size:${L.h1}px;line-height:1.06;letter-spacing:-0.03em;margin-top:${L.gap}px;text-wrap:balance}
    p{font-weight:400;font-size:${L.p}px;line-height:1.35;color:var(--muted);margin-top:${Math.max(L.gap * 0.6, 20)}px;text-wrap:pretty}
    .bar{position:absolute;left:0;right:0;bottom:0;height:${L.bar ?? 0}px;background:var(--blue)}
    </style></head><body>
    ${L.noBleed ? '' : `<div class="bleed">${bleed}</div>`}
    <div class="text">${L.noWordmark ? '' : `<div class="wm">${wm}</div>`}
    ${L.h1 ? `<h1>${L.headline ?? HEADLINE}</h1>` : ''}${L.p ? `<p>${SUBLINE}</p>` : ''}</div>
    <div class="bar"></div></body></html>`
}

// Text stays in the left part; the big mark bleeds off the right edge. On X and LinkedIn the profile picture
// covers the bottom left, so the text starts further right there.
const og = { left: 72, top: 84, textW: 720, wmH: 52, h1: 68, p: 27, gap: 56, bleedRight: -170, bleedTop: 150, bleedScale: 0.62, bar: 12 }
const social = [
  // 1200x630 Open Graph / Twitter card, for visualci.com and the docs.
  ['og-1200x630.png', 1200, 630, 'light', og],
  ['og-dark-1200x630.png', 1200, 630, 'dark', og],
  // GitHub repository social preview.
  ['github-social-preview-1280x640.png', 1280, 640, 'light', { ...og, left: 80, top: 92, textW: 780, h1: 70, bleedRight: -160 }],
  // X header, dark: text in the right three quarters, clear of the round avatar bottom left.
  ['x-header-1500x500.png', 1500, 500, 'dark', { left: 430, top: 132, textW: 760, noWordmark: true, wmH: 0, h1: 60, p: 25, gap: 0, bleedRight: -120, bleedTop: 150, bleedScale: 0.62, bar: 10 }],
  // LinkedIn page cover (rendered at 2x): text clear of the page logo bottom left.
  ['linkedin-cover-1584x396.png', 1584, 396, 'light', { left: 470, top: 96, textW: 820, noWordmark: true, wmH: 0, h1: 52, p: 23, gap: 0, bleedRight: -100, bleedTop: 120, bleedScale: 0.6, bar: 10 }],
  // Generic banner with the wordmark (directories, README headers).
  ['banner-1600x400.png', 1600, 400, 'light', { left: 80, top: 96, textW: 1100, wmH: 48, h1: 52, p: 0, gap: 40, bleedRight: -110, bleedTop: 110, bleedScale: 0.62, bar: 10 }],
  ['banner-dark-1600x400.png', 1600, 400, 'dark', { left: 80, top: 96, textW: 1100, wmH: 48, h1: 52, p: 0, gap: 40, bleedRight: -110, bleedTop: 110, bleedScale: 0.62, bar: 10 }],
]
for (const [file, w, h, theme, layout] of social) {
  const scale = file.startsWith('linkedin') ? 2 : 1
  const p = await browser.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: scale })
  await p.setContent(socialHtml({ w, h, theme, layout }))
  await p.evaluate(() => document.fonts.ready)
  await p.screenshot({ path: path.join(out, file) })
  await p.close()
}

await browser.close()
console.log(`Wrote ${Object.keys(svgs).length} SVGs, ${pngs.length + social.length} PNGs to ${out}`)
