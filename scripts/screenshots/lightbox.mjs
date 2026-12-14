// The /screenshots/ full-size view (the gallery library's) shows the screen that was clicked, at once, even while its
// image is still loading: the page's own lightbox once kept showing the screen opened before until the new image
// arrived (it reused one <img>, and with srcset the browser keeps the old picture on screen while the new one loads).
//
//   node lightbox.mjs [--base-url http://127.0.0.1:5151]   (checks.mjs runs it too)
//
// The page's images are the public gallery's (app.visualci.com/g/...). Here they're answered locally: the 1x copies at
// once, the 2x copies after a delay. At device scale 2 the lightbox asks for the 2x copy, so it opens a screen whose
// image hasn't loaded yet, the way a slow connection does.
import { chromium } from 'playwright'
import { pathToFileURL } from 'node:url'
import { STEADY_RASTER } from './raster.mjs'

// A 1×1 PNG: the check reads which URL each image shows, not its pixels. checks.mjs answers the gallery's images with
// it too.
export const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64',
)
const SLOW_MS = 3000

export async function checkLightbox(browser, base) {
  const ctx = await browser.newContext({ baseURL: base, viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 })
  try {
    await ctx.route('https://app.visualci.com/g/**', async (route) => {
      if (new URL(route.request().url()).pathname.endsWith('-2x.png')) await new Promise((r) => setTimeout(r, SLOW_MS))
      await route.fulfill({ status: 200, contentType: 'image/png', body: PNG }).catch(() => {})
    })
    const page = await ctx.newPage()
    await page.goto('/screenshots/')
    // The page is the shared gallery library's (visualci-gallery): cards at the gallery's size, a <dialog> to view one.
    const cards = page.locator('.vg-card:visible')
    if ((await cards.count()) < 2) throw new Error('lightbox: /screenshots/ has fewer than two screens to click')
    const box = page.locator('dialog.vg-box')
    // What the view shows: its title, and the URLs its image may draw (src and srcset), all of one screen's.
    const shown = () =>
      box.evaluate((d) => {
        const img = d.querySelector('.vg-box-view img')
        const urls = img ? [img.getAttribute('src'), ...(img.getAttribute('srcset') ?? '').split(',').map((c) => c.trim().split(' ')[0])].filter(Boolean) : []
        return { title: d.querySelector('.vg-box-title')?.textContent, urls, current: img?.currentSrc ?? '' }
      })
    const cardInfo = (i) =>
      cards.nth(i).evaluate((c) => ({ title: c.querySelector('.vg-card-title')?.textContent, href: c.querySelector('a.vg-thumb')?.getAttribute('href') }))
    // Gallery image URLs carry their version (?v=): compare paths, so a screen's 1x and 2x images both count as its own.
    const path = (url) => new URL(url, 'http://gallery.invalid').pathname
    const of = (href) => (url) => path(url).replace(/-2x\.png$/, '.png') === path(href)

    // Open the first screen and let its 2x image load, then close it.
    const first = await cardInfo(0)
    await cards.nth(0).locator('a.vg-thumb').click()
    await page
      .waitForFunction(() => {
        const img = document.querySelector('dialog.vg-box .vg-box-view img')
        return img && img.complete && new URL(img.currentSrc, location.href).pathname.endsWith('-2x.png')
      }, null, { timeout: SLOW_MS + 5000 })
      .catch(async () => {
        throw new Error(`lightbox: opening "${first.title}": its image never showed (${JSON.stringify(await shown())})`)
      })
    let s = await shown()
    if (s.title !== first.title) throw new Error(`lightbox: opened "${first.title}", the title says "${s.title}"`)
    await page.keyboard.press('Escape')
    await box.waitFor({ state: 'hidden' })

    // Open another while its 2x image is still on its way: its title, and only its own image, never the first's.
    const second = await cardInfo(1)
    await page.mouse.move(10, 10)
    await cards.nth(1).locator('a.vg-thumb').click()
    await page.waitForTimeout(300)
    s = await shown()
    if (s.title !== second.title) throw new Error(`lightbox: clicked "${second.title}", the title says "${s.title}"`)
    if (!s.urls.length || !s.urls.every(of(second.href)) || (s.current && !of(second.href)(s.current))) {
      throw new Error(`lightbox: clicked "${second.title}", and the view shows ${JSON.stringify(s)} while its image loads, not only its own`)
    }
    console.log(`lightbox: "${second.title}" shows only its own image while it loads, never "${first.title}"`)
  } finally {
    await ctx.close()
  }
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const i = process.argv.indexOf('--base-url')
  const base = i > 0 ? process.argv[i + 1] : 'http://127.0.0.1:5151'
  const browser = await chromium.launch({ args: STEADY_RASTER })
  try {
    await checkLightbox(browser, base)
  } catch (e) {
    console.error(e.message)
    process.exitCode = 1
  } finally {
    await browser.close()
  }
}
