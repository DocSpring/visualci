// The gallery library's own screenshots (clients/gallery): the contract's golden markup, hydrated by
// dist/gallery.iife.js and styled by its default gallery.css, at 1440 and 390 px wide, light and dark, as
// `gallery/<view>/<width>-<theme>.png` under the output folder. Its images are made up here (an SVG per URL, coloured
// by theme and labelled with the screen's name), so the shots need no network and come out the same every run.
//
//   node gallery.mjs [--out out/shots]     (visual.sh gallery runs it; needs `pnpm build` in clients/gallery/js)
import { mkdir, readFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright'

import { picture } from './gallery-pictures.mjs'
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
  // Titles and descriptions from visualci.yml's gallery.entries, and readable names where there's none (New session).
  { name: 'entries', fixture: 'entries' },
  // Tab URLs, served at a real address (every path gets the same page, as a one-page site's rewrite does): a link
  // naming a tab by its hash opens it, and in path mode a click moves to the tab's own page and title.
  {
    name: 'tabs-hash-link',
    fixture: 'fleetlayer',
    url: '/screenshots/#mac-approver',
    check: async (p) => {
      const shown = await p.getAttribute('[role="tab"][aria-selected="true"]', 'id')
      if (shown !== 'vg-tab-mac-approver') throw new Error(`#mac-approver opened ${shown}`)
    },
  },
  {
    name: 'tab-paths',
    fixture: 'tab-paths',
    url: '/screenshots/iphone',
    act: (p) => p.click('#vg-tab-web'),
    check: async (p) => {
      const at = await p.evaluate(() => [location.pathname, document.title])
      if (at[0] !== '/screenshots/web' || at[1] !== 'Fleetlayer on the web: screenshots') {
        throw new Error(`path mode: a click on Web left ${JSON.stringify(at)}`)
      }
    },
  },
  { name: 'strip', fixture: 'strip' },
  // A site's own dimensions: three themes and sizes as buttons, four languages as a combobox, its list open.
  { name: 'dimensions', fixture: 'dimensions' },
  { name: 'dimensions-combo', fixture: 'dimensions', act: (p) => p.click('#vg-panel-web .vg-combo-button'), viewport: true },
  // Every image opens whole in the full-size view: a screen, a window, and a full page too (read by zooming in).
  { name: 'lightbox', fixture: 'fleetlayer', act: (p) => p.click('[data-vg-screen="overview"] a'), viewport: true, fits: true },
  { name: 'lightbox-page', fixture: 'fleetlayer', act: (p) => openScreen(p, 'access'), viewport: true, fits: true },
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
      [...new Set([...document.querySelectorAll('.vg-img')].filter((i) => getComputedStyle(i).display !== 'none').map((i) => i.dataset.vgShown))],
    ])
    await ctx.close()
    const want = page ?? system
    if (accent !== 'rgb(1, 2, 3)') throw new Error(`gallery.css: --vg-accent set around the gallery didn't reach it (${accent})`)
    if (!themes.length || !themes.every((t) => t.split(' ').includes(want))) {
      throw new Error(`gallery.css before the script, page ${page ?? 'unset'}, system ${system}: shows ${JSON.stringify(themes)}, not ${want}`)
    }
  }
}

/** On a phone, the stylesheet alone shows what the script will: each fixture whose first tab has a phone size starts
 * on it before the script runs (data-vg-narrow), so hydrating moves no card and swaps no image (no layout shift). On a
 * wide screen the narrow marks change nothing (shared-images: one file for different themes at each size). */
async function checkNarrow(browser, css, iife) {
  for (const fixture of ['fleetlayer', 'dimensions', 'widths', 'thumbs', 'light-only', 'shared-images']) {
    const markup = await readFile(join(gallery, 'contract/fixtures', fixture, 'gallery.html'), 'utf8')
    for (const [width, page, system] of [390, 1280].flatMap((w) =>
      [['dark', 'light'], ['light', 'dark'], [null, 'dark'], [null, 'light']].map((t) => [w, ...t]),
    )) {
      const ctx = await browser.newContext({ viewport: { width, height: 844 }, colorScheme: system })
      await ctx.route('https://app.visualci.com/g/**', (route) => route.fulfill({ status: 404 }))
      const p = await ctx.newPage()
      await p.setContent(
        `<!doctype html><html${page ? ` data-theme="${page}"` : ''}><head><meta name="viewport" content="width=device-width">` +
          `<style>${css}</style></head><body><main>${markup}</main></body></html>`,
      )
      const seen = () =>
        p.evaluate(() =>
          [...document.querySelectorAll('.vg-panel:not([hidden]) .vg-card')].map((c) => {
            const r = c.getBoundingClientRect()
            const img = [...c.querySelectorAll('.vg-img')].find((i) => getComputedStyle(i).display !== 'none')
            return `${c.dataset.vgScreen} ${Math.round(r.x)},${Math.round(r.y)} ${Math.round(r.width)}x${Math.round(r.height)} ${img?.dataset.vgFor ?? 'none'}`
          }),
        )
      const before = await seen()
      await p.addScriptTag({ path: iife })
      await p.evaluate(() => window.VisualCIGallery.hydrate(document.querySelector('main')))
      const after = await seen()
      await ctx.close()
      const changed = after.filter((line, i) => line !== before[i])
      if (before.length !== after.length || changed.length) {
        throw new Error(
          `gallery.css before the script, ${fixture} at ${width} px, page ${page ?? 'unset'}, system ${system}: hydrating moved or changed ` +
            `cards (layout shift):\n  before ${before.join('\n         ')}\n  after  ${after.join('\n         ')}`,
        )
      }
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
          const html =
            `<!doctype html><html lang="en" data-theme="${theme}"><head><meta charset="utf-8"><title>Screenshots</title>` +
            `<meta name="viewport" content="width=device-width"><style>${css}${PAGE_CSS}</style></head>` +
            `<body><main>${markup}</main></body></html>`
          if (view.url) {
            await ctx.route('https://gallery.test/**', (route) => route.fulfill({ status: 200, contentType: 'text/html', body: html }))
            await page.goto(`https://gallery.test${view.url}`)
          } else await page.setContent(html)
          await page.addScriptTag({ path: iife })
          await page.evaluate(() => window.VisualCIGallery.hydrate(document.querySelector('main')))
          if (view.act) await view.act(page)
          if (view.check) await view.check(page)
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
                // The view caps a portrait shot at 390 px wide (gallery.css).
                cap: box.getAttribute('data-vg-shape') === 'portrait' ? 390 : Infinity,
                scrolls: box.scrollHeight > box.clientHeight + 1,
                pageScrolls: getComputedStyle(document.documentElement).overflow !== 'hidden',
              }
            })
            const at = `${view.name} at ${width} px ${theme}`
            if (v.fits !== view.fits) throw new Error(`${at}: data-vg-fit is ${v.fits}, expected ${view.fits}`)
            if (v.pageScrolls) throw new Error(`${at}: the page behind the open view can still scroll`)
            // Whole, with no scroll, as large as the view's width or height allows.
            if (v.scrolls || v.h > v.roomH + 1 || v.w > v.roomW + 1) throw new Error(`${at}: the image (${v.w}×${v.h}) doesn't fit ${v.roomW}×${v.roomH}`)
            if (v.h < v.roomH - 2 && v.w < Math.min(v.roomW, v.natural, v.cap) - 2) {
              throw new Error(`${at}: the image (${v.w}×${v.h}) is smaller than ${v.roomW}×${v.roomH} allows`)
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
    await checkNarrow(browser, css, iife)
  } finally {
    await browser.close()
  }
  console.log(`gallery: ${shots} screenshots in ${join(opts.out, 'gallery')}`)
}

await main()
