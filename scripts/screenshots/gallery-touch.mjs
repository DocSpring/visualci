// The gallery's full-size view, checked in real browsers where jsdom can't (clients/gallery's vitest covers the rest):
//
// - icons: each round button's icon (‹ › ×, the view's and the strip's) sits in the middle of its circle, measured
//   in pixels: the button is shot with and without its SVG, and the centre of the pixels that differ (the ink's
//   bounding box) must be within 0.5 CSS px of the circle's centre, across and down. Chromium and WebKit, desktop
//   (1440 px, device scale 2) and phone (390 px, scale 3).
// - double tap: in WebKit with touch, two quick taps on › keep the page at scale 1 and step twice.
// - double click: in Chromium and WebKit, a mouse double click on › (and on a disabled › at the end) selects no text
//   and no picture, and steps twice; the title can still be selected by a double click or a drag.
// - no flash: with the full-size images slow to arrive, stepping never shows a frame without a loaded picture in the
//   view, with each transition (none, slide, crossfade).
// - webp: thumbnails a browser can't decode fall back to their originals (gallery-webp.mjs).
// - swipe: in Chromium with real touch events, the picture follows the finger, its neighbour comes in beside it, a
//   drag past a third goes on and a short one springs back.
//
//   node gallery-touch.mjs [--report out.json]   (visual.sh gallery runs it; needs `pnpm build` in clients/gallery/js)
import { readFile, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium, webkit } from 'playwright'

import { picture } from './gallery-pictures.mjs'
import { checkWebpFallback } from './gallery-webp.mjs'
import { STEADY_RASTER } from './raster.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const gallery = join(here, '../../clients/gallery')
const TOLERANCE = 0.5

const report = process.argv.includes('--report') ? process.argv[process.argv.indexOf('--report') + 1] : null
const iife = join(gallery, 'js/dist/gallery.iife.js')
const css = await readFile(join(gallery, 'js/dist/gallery.css'), 'utf8').catch(() => {
  throw new Error('clients/gallery/js/dist is missing: run pnpm build in clients/gallery/js first')
})

async function fixture(name) {
  const dir = join(gallery, 'contract/fixtures', name)
  const markup = await readFile(join(dir, 'gallery.html'), 'utf8')
  const manifest = JSON.parse(await readFile(join(dir, 'manifest.json'), 'utf8'))
  const sizes = new Map(manifest.groups.flatMap((g) => g.items.map((i) => [i.url, [i.width, i.height]])))
  return { markup, sizes }
}

/** A page with a fixture's gallery, hydrated. `attrs` go on the section; `slow` delays the full-size images; `fails`
 * (a URL pattern) answers those requests with a network error, after `failAfter` ms; `before` runs ahead of hydrate. */
async function open(ctx, name, { attrs = '', slow = 0, fails = null, failAfter = 0, before = null } = {}) {
  let { markup, sizes } = await fixture(name)
  // The fixture's cards show the originals themselves, which the grid would have loaded: here the view gets its own
  // URL for each (data-src-full), and those arrive late, the way a slow connection brings a large original.
  if (slow) markup = markup.replace(/ src="([^"]+\.png)"/g, ' src="$1" data-src-full="$1?full"')
  await ctx.route('https://app.visualci.com/g/**', async (route) => {
    const url = route.request().url()
    if (slow && url.endsWith('?full')) await new Promise((r) => setTimeout(r, slow))
    if (fails?.test(url)) return void (await new Promise((r) => setTimeout(r, failAfter)), await route.abort().catch(() => {}))
    await route.fulfill({ status: 200, contentType: 'image/svg+xml', body: picture(url, sizes) }).catch(() => {})
  })
  const page = await ctx.newPage()
  await page.setContent(
    `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width">` +
      `<style>${css} body{margin:0;padding:24px;font-family:"DejaVu Sans",sans-serif}</style></head>` +
      `<body><main>${markup.replace('<section class="vg" data-vg ', `<section class="vg" data-vg ${attrs} `)}</main></body></html>`,
  )
  await page.addScriptTag({ path: iife })
  if (before) await before(page)
  await page.evaluate(() => window.VisualCIGallery.hydrate(document.querySelector('main')))
  return page
}

const openFirst = (page) => page.locator('.vg-panel:not([hidden]) .vg-card a').first().click()
const title = (page) => page.locator('dialog.vg-box .vg-box-title').textContent()
const waitPicture = (page) =>
  page.waitForFunction(() => {
    const img = document.querySelector('dialog.vg-box .vg-box-view > img')
    return img && img.complete && img.naturalWidth > 0
  })

// --- Icons -------------------------------------------------------------------------------------------------------

/** Decodes a PNG in the page (canvas), returning the bounding box of pixels that differ between two shots. */
async function inkBox(page, withIcon, without) {
  return page.evaluate(
    async ([a, b]) => {
      const pixels = async (b64) => {
        const bmp = await createImageBitmap(await (await fetch(`data:image/png;base64,${b64}`)).blob())
        const c = new OffscreenCanvas(bmp.width, bmp.height)
        const g = c.getContext('2d')
        g.drawImage(bmp, 0, 0)
        return { w: bmp.width, h: bmp.height, d: g.getImageData(0, 0, bmp.width, bmp.height).data }
      }
      const [p, q] = await Promise.all([pixels(a), pixels(b)])
      let x0 = Infinity, y0 = Infinity, x1 = -1, y1 = -1
      for (let y = 0; y < p.h; y++)
        for (let x = 0; x < p.w; x++) {
          const i = (y * p.w + x) * 4
          const diff = Math.abs(p.d[i] - q.d[i]) + Math.abs(p.d[i + 1] - q.d[i + 1]) + Math.abs(p.d[i + 2] - q.d[i + 2])
          if (diff > 24) {
            x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y)
          }
        }
      return x1 < 0 ? null : { x0, y0, x1, y1 }
    },
    [withIcon.toString('base64'), without.toString('base64')],
  )
}

async function measureIcon(page, button, scale) {
  await page.mouse.move(0, 0)
  const r = await button.evaluate((el) => {
    const b = el.getBoundingClientRect()
    return { x: b.x, y: b.y, w: b.width, h: b.height }
  })
  // A clip on whole CSS pixels around the button, so the circle's centre is known exactly in the shot.
  const clip = { x: Math.floor(r.x) - 2, y: Math.floor(r.y) - 2, width: Math.ceil(r.w) + 4, height: Math.ceil(r.h) + 4 }
  const shot = () => page.screenshot({ clip, animations: 'disabled', caret: 'hide' })
  const withIcon = await shot()
  await button.evaluate((el) => (el.querySelector('svg').style.visibility = 'hidden'))
  const without = await shot()
  await button.evaluate((el) => (el.querySelector('svg').style.visibility = ''))
  const box = await inkBox(page, withIcon, without)
  if (!box) throw new Error('no ink found')
  const inkX = (box.x0 + box.x1 + 1) / 2 / scale
  const inkY = (box.y0 + box.y1 + 1) / 2 / scale
  const cx = r.x + r.w / 2 - clip.x
  const cy = r.y + r.h / 2 - clip.y
  return { dx: +(inkX - cx).toFixed(3), dy: +(inkY - cy).toFixed(3), size: `${r.w}×${r.h}`, ink: `${(box.x1 - box.x0 + 1) / scale}×${(box.y1 - box.y0 + 1) / scale}` }
}

async function checkIcons(browserType, launch) {
  const browser = await browserType.launch(launch)
  const rows = []
  try {
    for (const [device, viewport, scale] of [['desktop', { width: 1440, height: 900 }, 2], ['phone', { width: 390, height: 844 }, 3]]) {
      const ctx = await browser.newContext({ viewport, deviceScaleFactor: scale, reducedMotion: 'reduce' })
      try {
        const page = await open(ctx, 'fleetlayer')
        await openFirst(page)
        await waitPicture(page)
        for (const [label, sel] of [['previous', '[data-vg-step="-1"]'], ['next', '[data-vg-step="1"]'], ['close', '[data-vg-close]']]) {
          rows.push({ browser: browserType.name(), device, button: label, ...(await measureIcon(page, page.locator(`dialog.vg-box ${sel}`), scale)) })
        }
        const strip = await open(ctx, 'strip')
        for (const [label, sel] of [['strip back', '.vg-strip-prev'], ['strip forward', '.vg-strip-next']]) {
          const b = strip.locator(sel)
          // The strip hides its back button at the start: scroll a little so both show.
          await strip.evaluate(() => document.querySelector('.vg-track')?.scrollBy({ left: 40 }))
          await strip.waitForTimeout(50)
          if (!(await b.isVisible())) continue
          rows.push({ browser: browserType.name(), device, button: label, ...(await measureIcon(strip, b, scale)) })
        }
      } finally {
        await ctx.close()
      }
    }
  } finally {
    await browser.close()
  }
  return rows
}

// --- Double tap (WebKit) -----------------------------------------------------------------------------------------

async function checkDoubleTap() {
  const browser = await webkit.launch()
  try {
    const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 3, isMobile: true, hasTouch: true })
    const page = await open(ctx, 'fleetlayer')
    await page.locator('.vg-panel:not([hidden]) .vg-card a').first().tap()
    await waitPicture(page)
    const order = await page.$$eval('.vg-panel:not([hidden]) .vg-card:not([hidden])', (cards) =>
      cards.filter((c) => c.offsetParent !== null).map((c) => c.querySelector('.vg-card-title').textContent),
    )
    const titles = [await title(page)]
    const next = page.locator('dialog.vg-box [data-vg-step="1"]')
    const box = await next.boundingBox()
    const x = box.x + box.width / 2
    const y = box.y + box.height / 2
    await page.touchscreen.tap(x, y)
    await page.waitForTimeout(120)
    titles.push(await title(page))
    await page.touchscreen.tap(x, y)
    await page.waitForTimeout(600)
    titles.push(await title(page))
    const scale = await page.evaluate(() => window.visualViewport?.scale ?? 1)
    await ctx.close()
    if (scale !== 1) throw new Error(`double tap: two quick taps on › zoomed the page to ${scale}`)
    // Two steps through the tab's cards (going round), whatever their number.
    const want = [0, 1, 2].map((i) => order[i % order.length])
    if (JSON.stringify(titles) !== JSON.stringify(want)) {
      throw new Error(`double tap: two quick taps on › showed ${JSON.stringify(titles)}, not ${JSON.stringify(want)}`)
    }
    return { scale, titles }
  } finally {
    await browser.close()
  }
}

// --- Double click ------------------------------------------------------------------------------------------------

// A real mouse double click on ›, in the middle of the gallery and on the last screen (where › is disabled, with
// data-vg-wrap="off"), selects nothing (no text, no picture) and steps as two clicks do.
async function checkDoubleClick(browserType, launch) {
  const browser = await browserType.launch(launch)
  const name = browserType.name()
  try {
    const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } })
    const page = await open(ctx, 'fleetlayer', { attrs: 'data-vg-wrap="off"' })
    const order = await page.$$eval('.vg-panel:not([hidden]) .vg-card:not([hidden])', (cards) =>
      cards.filter((c) => c.offsetParent !== null).map((c) => c.querySelector('.vg-card-title').textContent),
    )
    if (order.length < 4) throw new Error(`double click (${name}): the fixture's tab has ${order.length} screens, too few to check`)
    await openFirst(page)
    await waitPicture(page)
    const next = page.locator('dialog.vg-box [data-vg-step="1"]')
    const selected = () =>
      page.evaluate(() => {
        const s = getSelection()
        if (!s || s.rangeCount === 0 || s.isCollapsed) return ''
        return s.toString() || '(the picture)'
      })
    await next.dblclick()
    await page.waitForTimeout(150)
    const middle = { title: await title(page), selected: await selected() }
    if (middle.selected) throw new Error(`double click (${name}): a double click on › selected ${JSON.stringify(middle.selected)}`)
    if (middle.title !== order[2]) throw new Error(`double click (${name}): a double click on › showed ${middle.title}, not ${order[2]}`)
    while (!(await next.isDisabled())) await next.click()
    const last = await title(page)
    const box = await next.boundingBox()
    await page.mouse.dblclick(box.x + box.width / 2, box.y + box.height / 2)
    await page.waitForTimeout(150)
    const end = { title: await title(page), selected: await selected() }
    if (end.selected) throw new Error(`double click (${name}): a double click on the disabled › selected ${JSON.stringify(end.selected)}`)
    if (end.title !== last) throw new Error(`double click (${name}): a double click on the disabled › moved from ${last} to ${end.title}`)
    // The title can still be selected, by a double click and by a drag across it.
    // The title's text, not its box, which stretches across the bar.
    const t = await page.evaluate(() => {
      const range = document.createRange()
      range.selectNodeContents(document.querySelector('dialog.vg-box .vg-box-title'))
      const r = range.getBoundingClientRect()
      return { x: r.x, y: r.y, width: r.width, height: r.height }
    })
    await page.mouse.dblclick(t.x + t.width / 2, t.y + t.height / 2)
    const word = await selected()
    await page.evaluate(() => getSelection()?.removeAllRanges())
    await page.mouse.move(t.x + 1, t.y + t.height / 2)
    await page.mouse.down()
    await page.mouse.move(t.x + t.width - 1, t.y + t.height / 2, { steps: 8 })
    await page.mouse.up()
    const dragged = await selected()
    if (!word.trim() || !last.includes(word.trim())) throw new Error(`double click (${name}): a double click on the title selected ${JSON.stringify(word)}`)
    if (!dragged.trim() || !last.includes(dragged.trim())) throw new Error(`double click (${name}): a drag across the title selected ${JSON.stringify(dragged)}`)
    return { browser: name, middle: middle.title, last, word: word.trim(), dragged: dragged.trim() }
  } finally {
    await browser.close()
  }
}

// --- No flash ----------------------------------------------------------------------------------------------------

async function checkNoFlash(transition) {
  const browser = await chromium.launch({ args: STEADY_RASTER })
  try {
    const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } })
    // No preloading: every step waits for its picture, the worst case.
    const attrs = `data-vg-preload="off" data-vg-transition="${transition} ${transition} ${transition}"`
    const page = await open(ctx, 'fleetlayer', { attrs, slow: 700 })
    await openFirst(page)
    await waitPicture(page)
    // Every frame from here: is a loaded picture on show in the view?
    await page.evaluate(() => {
      window.__empty = 0
      window.__frames = 0
      const tick = () => {
        const view = document.querySelector('dialog.vg-box .vg-box-view')
        const ok = [...view.querySelectorAll('img')].some((i) => i.complete && i.naturalWidth > 0 && getComputedStyle(i).visibility !== 'hidden')
        window.__frames++
        if (!ok) window.__empty++
        if (document.querySelector('dialog.vg-box').open) requestAnimationFrame(tick)
      }
      requestAnimationFrame(tick)
    })
    const titles = [await title(page)]
    // Steps quicker than the pictures arrive, then one at a time.
    for (const wait of [250, 250, 1200, 1200]) {
      await page.keyboard.press('ArrowRight')
      titles.push(await title(page))
      await page.waitForTimeout(wait)
    }
    const { empty, frames } = await page.evaluate(() => ({ empty: window.__empty, frames: window.__frames }))
    const slowHint = await page.evaluate(() => document.querySelector('.vg-box-view').hasAttribute('data-vg-loading'))
    await ctx.close()
    if (titles.some((t, i) => i > 0 && t === titles[i - 1])) throw new Error(`no flash (${transition}): stepping didn't move on (${JSON.stringify(titles)})`)
    if (empty > 0) throw new Error(`no flash (${transition}): ${empty} of ${frames} frames showed no loaded picture`)
    if (slowHint) throw new Error(`no flash (${transition}): the loading hint stayed on`)
    return { transition, frames, empty }
  } finally {
    await browser.close()
  }
}

// --- Swipe (Chromium, real touch events) --------------------------------------------------------------------------

async function checkSwipe() {
  const browser = await chromium.launch({ args: STEADY_RASTER })
  try {
    const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 3, isMobile: true, hasTouch: true })
    const page = await open(ctx, 'fleetlayer')
    await page.locator('.vg-panel:not([hidden]) .vg-card a').first().tap()
    await waitPicture(page)
    const cdp = await ctx.newCDPSession(page)
    const touch = (type, x) =>
      cdp.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x, y: 420, id: 1 }] })
    const drag = async (from, to, steps, pause) => {
      await touch('touchStart', from)
      for (let i = 1; i <= steps; i++) {
        await touch('touchMove', from + ((to - from) * i) / steps)
        await page.waitForTimeout(pause)
      }
    }
    const state = () =>
      page.evaluate(() => {
        const view = document.querySelector('.vg-box-view')
        const pic = view.querySelector(':scope > img')
        const pane = view.querySelector('.vg-box-pane')
        return { pic: pic?.style.transform ?? '', pane: pane?.style.transform ?? null, title: document.querySelector('.vg-box-title').textContent }
      })
    const first = (await state()).title
    // A short, slow drag: follows the finger, then springs back.
    await drag(300, 240, 6, 40)
    const mid = await state()
    if (mid.pic !== 'translateX(-60px)' || !mid.pane) throw new Error(`swipe: mid-drag the view shows ${JSON.stringify(mid)}`)
    await touch('touchEnd')
    await page.waitForTimeout(500)
    const back = await state()
    if (back.title !== first || back.pic !== '' || back.pane !== null) throw new Error(`swipe: a short drag didn't spring back (${JSON.stringify(back)})`)
    // Past a third: goes on to the next screen.
    await drag(340, 120, 8, 16)
    await touch('touchEnd')
    await page.waitForTimeout(800)
    const on = await state()
    if (on.title === first) throw new Error('swipe: a long drag stayed on the same screen')
    await ctx.close()
    return { mid: mid.pic, went: [first, on.title] }
  } finally {
    await browser.close()
  }
}

// --- Run ---------------------------------------------------------------------------------------------------------

const icons = [...(await checkIcons(chromium, { args: STEADY_RASTER })), ...(await checkIcons(webkit, {}))]
for (const r of icons) console.log(`icon ${r.browser} ${r.device} ${r.button}: ${r.dx >= 0 ? '+' : ''}${r.dx} px across, ${r.dy >= 0 ? '+' : ''}${r.dy} px down (button ${r.size}, ink ${r.ink})`)
const off = icons.filter((r) => Math.abs(r.dx) > TOLERANCE || Math.abs(r.dy) > TOLERANCE)
const tap = await checkDoubleTap()
console.log(`double tap (WebKit): page scale ${tap.scale}, ${JSON.stringify(tap.titles)}`)
const dbl = [await checkDoubleClick(chromium, { args: STEADY_RASTER }), await checkDoubleClick(webkit, {})]
for (const d of dbl) console.log(`double click (${d.browser}): › twice to ${d.middle}, the disabled › on ${d.last}: nothing selected; the title selects ${JSON.stringify(d.word)} and ${JSON.stringify(d.dragged)}`)
const flash = []
for (const t of ['none', 'slide', 'crossfade']) flash.push(await checkNoFlash(t))
for (const f of flash) console.log(`no flash (${f.transition}): ${f.frames} frames, ${f.empty} without a picture`)
const swipe = await checkSwipe()
console.log(`swipe (Chromium touch): mid-drag ${swipe.mid}; went ${JSON.stringify(swipe.went)}`)
const webp = [...(await checkWebpFallback(chromium, { args: STEADY_RASTER }, open)), ...(await checkWebpFallback(webkit, {}, open))]
for (const w of webp) console.log(`webp fallback (${w.browser}, ${w.when}): ${w.thumbs} thumbnails showed their originals`)
if (report) await writeFile(report, JSON.stringify({ icons, tap, dbl, flash, swipe, webp }, null, 2))
if (off.length) throw new Error(`icons off centre by more than ${TOLERANCE} px: ${JSON.stringify(off)}`)
