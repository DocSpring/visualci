// The /screenshots/ lightbox shows the screen that was clicked, at once, even while its image is still loading: it
// used to keep showing the screen opened before until the new image arrived (it reused one <img>, and with srcset the
// browser keeps the old picture on screen while the new one loads).
//
//   node lightbox.mjs [--base-url http://127.0.0.1:5151]   (checks.mjs runs it too)
//
// The page's images are the public gallery's (app.visualci.com/g/...). Here they're answered locally: the 1x copies at
// once, the 2x copies after a delay. At device scale 2 the lightbox asks for the 2x copy, so it opens a screen whose
// image hasn't loaded yet, the way a slow connection does.
import { chromium } from 'playwright'
import { pathToFileURL } from 'node:url'
import { STEADY_RASTER } from './raster.mjs'

// A 1×1 PNG: the check reads which URL each image shows, not its pixels.
const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64',
)
const SLOW_MS = 3000

export async function checkLightbox(browser, base) {
  const ctx = await browser.newContext({ baseURL: base, viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 })
  try {
    await ctx.route('https://app.visualci.com/g/**', async (route) => {
      if (/-2x\.png$/.test(new URL(route.request().url()).pathname)) await new Promise((r) => setTimeout(r, SLOW_MS))
      await route.fulfill({ status: 200, contentType: 'image/png', body: PNG }).catch(() => {})
    })
    const page = await ctx.newPage()
    await page.goto('/screenshots/')
    const cards = page.locator('.gx-card')
    if ((await cards.count()) < 2) {
      // The page is built from the live gallery's manifest; a build that couldn't fetch it has no cards to click.
      console.log('lightbox: skipped, /screenshots/ has no screens (its manifest was unreachable at build time)')
      return
    }
    const lightbox = page.locator('dialog.gx-lightbox')
    // What the lightbox shows: its title, and the pictures on screen in it (each visible image's currentSrc: what the
    // browser is drawing, which for a reused <img> stays the old picture until the new one has loaded).
    const shown = () =>
      lightbox.evaluate((d) => {
        const visible = (el) => {
          const style = getComputedStyle(el)
          return style.display !== 'none' && style.visibility !== 'hidden' && style.opacity !== '0' && el.getClientRects().length > 0
        }
        const pictures = [...d.querySelectorAll('.gx-lb-view img')].filter((i) => visible(i) && i.currentSrc)
        return { title: d.querySelector('.gx-lb-title')?.textContent, pictures: pictures.map((i) => i.currentSrc) }
      })
    // A screen's pictures: its 1x URL, or its 2x copy (the same URL ending in -2x.png).
    const of = (href) => (src) => src.replace(/-2x\.png$/, '.png') === href
    const cardInfo = (i) =>
      cards.nth(i).evaluate((c) => ({ title: c.dataset.title, href: c.getAttribute('href'), thumb: c.querySelector('img')?.currentSrc }))
    const loaded = (href, timeout, step) =>
      page.waitForFunction(
        (href) =>
          [...document.querySelectorAll('dialog.gx-lightbox .gx-lb-view img')].some(
            (i) => i.complete && i.currentSrc === href.replace(/\.png$/, '-2x.png') && getComputedStyle(i).opacity !== '0',
          ),
        href,
        // Loaded: the screen's 2x copy on screen (at device scale 2 the lightbox takes it; the thumbnails are 1x).
        { timeout },
      ).catch(async () => {
        throw new Error(`lightbox: ${step}: its image never showed (${JSON.stringify(await shown())})`)
      })

    // Open the first screen and let its full image load, then close it.
    const first = await cardInfo(0)
    await cards.nth(0).locator('.gx-thumb').click()
    await loaded(first.href, SLOW_MS + 5000, `opening "${first.title}"`)
    await page.waitForFunction(() => !document.querySelector('.gx-lb-frame[data-loading]'), null, { timeout: SLOW_MS + 5000 })
    let s = await shown()
    if (s.title !== first.title) throw new Error(`lightbox: opened "${first.title}", the title says "${s.title}"`)
    await page.keyboard.press('Escape')
    await lightbox.waitFor({ state: 'hidden' })

    // Open another while its full image is still on its way: its title, and only its own pictures on screen (its
    // thumbnail stands in), never the first screen's.
    const second = await cardInfo(1)
    await page.mouse.move(10, 10)
    await cards.nth(1).locator('.gx-thumb').click()
    await page.waitForTimeout(300)
    s = await shown()
    if (s.title !== second.title) throw new Error(`lightbox: clicked "${second.title}", the title says "${s.title}"`)
    const stale = s.pictures.filter(of(first.href))
    if (stale.length) throw new Error(`lightbox: clicked "${second.title}", and it shows "${first.title}" (${stale.join(', ')}) while the new image loads`)
    if (!s.pictures.length || !s.pictures.every(of(second.href))) {
      throw new Error(`lightbox: clicked "${second.title}", and it shows ${JSON.stringify(s.pictures)} instead of its thumbnail`)
    }
    // Then its own full image takes over.
    await loaded(second.href, SLOW_MS + 5000, `opening "${second.title}"`)
    console.log(`lightbox: "${second.title}" shows at once while its image loads (its thumbnail stands in), never "${first.title}"`)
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
