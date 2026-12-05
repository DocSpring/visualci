// The gallery library's own screenshots (clients/gallery): the contract's golden markup, hydrated by
// dist/gallery.iife.js and styled by its default gallery.css, at 1440 and 390 px wide, light and dark, as
// `gallery/<view>/<width>-<theme>.png` under the output folder. Its images are made up here (an SVG per URL, coloured
// by theme and labelled with the screen's name), so the shots need no network and come out the same every run.
//
//   node gallery.mjs [--out out/shots]     (visual.sh capture runs it; needs `pnpm build` in clients/gallery/js)
import { mkdir, readFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright'

import { STEADY_RASTER } from './raster.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const gallery = join(here, '../../clients/gallery')

function args() {
  const out = { out: 'out/shots' }
  const argv = process.argv.slice(2)
  for (let i = 0; i < argv.length; i++) {
    const key = argv[i].replace(/^--/, '')
    if (!(key in out)) throw new Error(`unknown option ${argv[i]}`)
    out[key] = argv[++i]
  }
  return out
}

/** A made-up screenshot for a gallery URL, at the size its fixture's manifest gives: dark or light from the name, the
 * screen's name written on it. */
function picture(url, sizes) {
  const name = decodeURIComponent(new URL(url).pathname.split('/').slice(4).join('/')).replace(/\.[a-z]+$/, '')
  const dark = /-dark(-|$)|\/\d+-dark/.test(name)
  const [w, h] = sizes.get(url) ?? [1440, 900]
  const bg = dark ? '#16181d' : '#f6f7f9'
  const panel = dark ? '#23262d' : '#ffffff'
  const ink = dark ? '#e6e8ec' : '#1d2129'
  const accent = dark ? '#7aa2ff' : '#2f5bd3'
  const s = w / 390
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">
<rect width="${w}" height="${h}" fill="${bg}"/>
<rect x="0" y="0" width="${w}" height="${16 * s}" fill="${panel}"/>
<rect x="${12 * s}" y="${5 * s}" width="${40 * s}" height="${6 * s}" rx="${3 * s}" fill="${accent}"/>
<rect x="${12 * s}" y="${28 * s}" width="${w - 24 * s}" height="${h * 0.4}" rx="${6 * s}" fill="${panel}"/>
<rect x="${24 * s}" y="${44 * s}" width="${w * 0.4}" height="${8 * s}" rx="${4 * s}" fill="${accent}"/>
<text x="${24 * s}" y="${80 * s}" font-family="DejaVu Sans, sans-serif" font-size="${14 * s}" fill="${ink}">${name}</text>
</svg>`
}

const PAGE_CSS = `
  html { color-scheme: light; }
  html[data-theme="dark"] { color-scheme: dark; }
  body { margin: 0; padding: 32px 24px; font-family: "DejaVu Sans", sans-serif; background: Canvas; color: CanvasText; }
  main { max-width: 1200px; margin: 0 auto; }
  *, *::before, *::after { animation: none !important; transition: none !important; caret-color: transparent !important; }
  /* A host page's article styles, which outrank an element reset: the gallery must look the same under them. */
  main h2, main h3 { margin: 40px 0 12px; }
  main p, main ul { margin: 0 0 16px; }
  main ul { padding-left: 24px; }
  main li + li { margin-top: 4px; }
  /* Docs themes' heavier ones, each a little over the theme's own weight: Material for MkDocs'
   * \`.md-typeset ul:not([hidden])\` (0,2,1) and \`[dir="ltr"] .md-typeset ul li\` (0,2,2), and its and VitePress's
   * \`.md-typeset h2\`, \`.vp-doc h2\` (0,1,1). */
  main:not(.a) ul:not([hidden]) { display: flow-root; margin: 1em 0 1em 0.625em; padding: 0; }
  main:not(.a):not(.b) ul li { margin: 0 0 0.5em 1.25em; }
  main:not(.a) h2 { border-top: 1px solid; padding-top: 24px; margin-top: 48px; font-size: 1.5625em; font-weight: 300; letter-spacing: -0.01em; }
  main:not(.a) h3 { font-size: 1.25em; font-weight: 400; letter-spacing: -0.01em; }
`

/** Opens a screen's full-size view by its key (a phone-width page hides a desktop-only card). */
const openScreen = (page, key) => page.evaluate((k) => window.VisualCIGallery.hydrate(document.querySelector('main')).open(k), key)

// What each shot shows: a fixture's markup, and what to do before the shot.
const VIEWS = [
  { name: 'grid', fixture: 'fleetlayer' },
  { name: 'grid-phone-tab', fixture: 'fleetlayer', act: (p) => p.click('[role="tab"] >> nth=1') },
  { name: 'titled', fixture: 'visualci' },
  { name: 'strip', fixture: 'strip' },
  // One screen's worth (a desktop or phone screen, a window) fits the full-size view whole; a full page scrolls in it.
  { name: 'lightbox', fixture: 'fleetlayer', act: (p) => p.click('[data-vg-screen="overview"] a'), viewport: true, fits: true },
  { name: 'lightbox-page', fixture: 'fleetlayer', act: (p) => openScreen(p, 'access'), viewport: true, fits: false },
  {
    name: 'lightbox-window',
    fixture: 'fleetlayer',
    act: (p) => openScreen(p, 'mac/proposal'),
    viewport: true,
    fits: true,
  },
]

/** The stylesheet alone, before any script: a --vg-* variable set on an element around the gallery reaches it, and
 * the theme follows <html data-theme> over the reader's setting. */
async function checkCascade(browser, css) {
  const markup = await readFile(join(gallery, 'contract/fixtures/fleetlayer/gallery.html'), 'utf8')
  for (const [page, system] of [['dark', 'light'], ['light', 'dark'], [null, 'dark'], [null, 'light']]) {
    const ctx = await browser.newContext({ colorScheme: system })
    const p = await ctx.newPage()
    await p.setContent(
      `<!doctype html><html${page ? ` data-theme="${page}"` : ''}><head><style>${css} .around { --vg-accent: rgb(1, 2, 3); }</style></head>` +
        `<body><div class="around">${markup}</div></body></html>`,
    )
    const [accent, themes] = await p.evaluate(() => [
      getComputedStyle(document.querySelector('.vg-tabs [role="tab"][aria-selected="true"]')).borderBottomColor,
      [...new Set([...document.querySelectorAll('.vg-img')].filter((i) => getComputedStyle(i).display !== 'none').map((i) => i.dataset.vgTheme))],
    ])
    await ctx.close()
    const want = page ?? system
    if (accent !== 'rgb(1, 2, 3)') throw new Error(`gallery.css: --vg-accent set around the gallery didn't reach it (${accent})`)
    if (!themes.length || !themes.every((t) => t.split(' ').includes(want))) {
      throw new Error(`gallery.css before the script, page ${page ?? 'unset'}, system ${system}: shows ${JSON.stringify(themes)}, not ${want}`)
    }
  }
}

async function main() {
  const opts = args()
  const iife = join(gallery, 'js/dist/gallery.iife.js')
  const css = await readFile(join(gallery, 'js/dist/gallery.css'), 'utf8').catch(() => {
    throw new Error(`${iife} and gallery.css are missing: run pnpm build in clients/gallery/js first`)
  })
  const browser = await chromium.launch({ args: STEADY_RASTER })
  let shots = 0
  try {
    for (const view of VIEWS) {
      const fixture = join(gallery, 'contract/fixtures', view.fixture)
      const markup = await readFile(join(fixture, 'gallery.html'), 'utf8')
      const manifest = JSON.parse(await readFile(join(fixture, 'manifest.json'), 'utf8'))
      const sizes = new Map(manifest.groups.flatMap((g) => g.items.map((i) => [i.url, [i.width, i.height]])))
      for (const width of [1440, 390]) {
        for (const theme of ['light', 'dark']) {
          const ctx = await browser.newContext({ viewport: { width, height: 900 }, colorScheme: theme, reducedMotion: 'reduce' })
          await ctx.route('https://app.visualci.com/g/**', (route) =>
            route.fulfill({ status: 200, contentType: 'image/svg+xml', body: picture(route.request().url(), sizes) }),
          )
          const page = await ctx.newPage()
          await page.setContent(
            `<!doctype html><html lang="en" data-theme="${theme}"><head><meta charset="utf-8">` +
              `<meta name="viewport" content="width=device-width"><style>${css}${PAGE_CSS}</style></head>` +
              `<body><main>${markup}</main></body></html>`,
          )
          await page.addScriptTag({ path: iife })
          await page.evaluate(() => window.VisualCIGallery.hydrate(document.querySelector('main')))
          if (view.act) await view.act(page)
          // Every image the shot shows, loaded.
          await page.evaluate(async () => {
            for (const img of document.images) img.loading = 'eager'
            await Promise.all([...document.images].map((i) => (i.complete ? null : new Promise((r) => (i.onload = i.onerror = r)))))
            await document.fonts.ready
            await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
          })
          const path = join(opts.out, 'gallery', view.name, `${width}-${theme}.png`)
          await mkdir(dirname(path), { recursive: true })
          await page.screenshot({ path, fullPage: !view.viewport, animations: 'disabled' })
          if (view.fits !== undefined) {
            const v = await page.evaluate(() => {
              const img = document.querySelector('.vg-box-view img')
              const box = document.querySelector('.vg-box-view')
              const r = img.getBoundingClientRect()
              const pad = parseFloat(getComputedStyle(box).paddingTop) * 2
              return {
                fits: box.hasAttribute('data-vg-fit'),
                w: r.width,
                h: r.height,
                roomW: box.clientWidth - pad,
                roomH: box.clientHeight - pad,
                natural: Number(img.getAttribute('width')),
                // The view caps a phone shot at 390 px wide (gallery.css).
                cap: box.getAttribute('data-vg-size') === 'phone' ? 390 : Infinity,
                scrolls: box.scrollHeight > box.clientHeight + 1,
                pageScrolls: getComputedStyle(document.documentElement).overflow !== 'hidden',
              }
            })
            const at = `${view.name} at ${width} px ${theme}`
            if (v.fits !== view.fits) throw new Error(`${at}: data-vg-fit is ${v.fits}, expected ${view.fits}`)
            if (v.pageScrolls) throw new Error(`${at}: the page behind the open view can still scroll`)
            if (view.fits) {
              // Whole, with no scroll, as large as the view's width or height allows.
              if (v.scrolls || v.h > v.roomH + 1 || v.w > v.roomW + 1) throw new Error(`${at}: the image (${v.w}×${v.h}) doesn't fit ${v.roomW}×${v.roomH}`)
              if (v.h < v.roomH - 2 && v.w < Math.min(v.roomW, v.natural, v.cap) - 2) {
                throw new Error(`${at}: the image (${v.w}×${v.h}) is smaller than ${v.roomW}×${v.roomH} allows`)
              }
            } else {
              // The full page at its own size (up to the view's width), scrolling in the view.
              if (v.w < Math.min(v.roomW, v.natural) - 2) throw new Error(`${at}: shows the image ${v.w}px wide in ${v.roomW}px`)
              if (v.h > v.roomH + 1 && !v.scrolls) throw new Error(`${at}: a full-page capture taller than the view should scroll in it`)
            }
          }
          // No sideways scrolling, at any width, even on a page with no margin around the gallery.
          const overflow = await page.evaluate(() => {
            document.body.style.padding = '0'
            const over = document.documentElement.scrollWidth - document.documentElement.clientWidth
            document.body.style.padding = ''
            return over
          })
          if (overflow > 0) throw new Error(`gallery ${view.name} at ${width} px scrolls sideways by ${overflow}px`)
          await ctx.close()
          shots++
        }
      }
    }
    await checkCascade(browser, css)
  } finally {
    await browser.close()
  }
  console.log(`gallery: ${shots} screenshots in ${join(opts.out, 'gallery')}`)
}

await main()
