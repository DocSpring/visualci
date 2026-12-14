// Behaviour checks in a real browser, against the seeded server capture.mjs uses. Exits 1 on the first failure.
//
//   node checks.mjs [--base-url http://127.0.0.1:5151]
//
// - A brand-new account opening `/` lands on its organization, with "How did you hear" and the setup checklist.
// - Sign out goes straight to the signed-out home page, with no refresh (it used to leave the page on screen).
// - A snapshot's images render at a usable size (taller than 100 px at 1440), so a layer over them (pins, regions) never
//   collapses them.
// - The /screenshots/ lightbox shows the screen that was clicked while its image loads, never the one opened before
//   (lightbox.mjs).
// - No captured page is wider than a 390 px phone: nothing laid out past the right edge (the page clips sideways, so
//   that would be cut off), except inside a box that scrolls on its own (a code block). Waits like capture.mjs does.
// - The sticky bars (the app's header, the docs' nav) blur what scrolls under them, so text there can't be
//   read through them: their computed backdrop-filter is a blur, which the CSS build once dropped for Chrome.
// - An open Select, with the page scrolled, leaves the sticky header and the page where they were, at 1440 and 390,
//   and keeps its pointer.
// - The homepage's PDF shot (app/snapshot/pdf, the receipt in acme/web build 3) has a changed region's box in the top
//   1,100 px the homepage shows of it (landing-screenshots.css .lp-shot-crop): a page with nothing to look at above
//   the change pushed it out of view once (11 Dec 2026).
import { chromium } from 'playwright'
import { EMAIL, pages, signInEmail } from './pages.mjs'
import { GALLERY } from '../../frontend/scripts/gallery-url.mjs'
import { PNG, checkLightbox } from './lightbox.mjs'
import { STEADY_RASTER } from './raster.mjs'

const arg = (name, fallback) => {
  const i = process.argv.indexOf(name)
  return i > 0 ? process.argv[i + 1] : fallback
}
const BASE = arg('--base-url', 'http://127.0.0.1:5151')

const browser = await chromium.launch({ args: STEADY_RASTER })
try {
  await checkLightbox(browser, BASE)

  {
    const ctx = await browser.newContext({ baseURL: BASE })
    const page = await ctx.newPage()
    const blur = (selector) => page.locator(selector).evaluate((el) => getComputedStyle(el).backdropFilter)
    await page.goto('/docs/')
    if ((await blur('.lp-nav')) !== 'blur(8px)') throw new Error(`the docs nav's backdrop-filter is ${await blur('.lp-nav')}`)
    const res = await ctx.request.post('/auth/dev-login', { data: { email: EMAIL } })
    if (!res.ok()) throw new Error(`dev-login: HTTP ${res.status()}`)
    await page.goto('/acme/settings')
    if ((await blur('.topbar')) !== 'blur(8px)') throw new Error(`the header's backdrop-filter is ${await blur('.topbar')}`)
    console.log('sticky bars: the header and the docs nav blur what scrolls under them')
    await ctx.close()
  }

  {
    const ctx = await browser.newContext({ baseURL: BASE })
    const email = `newcomer-${Date.now()}@example.com`
    const res = await ctx.request.post('/auth/dev-login', { data: { email } })
    if (!res.ok()) throw new Error(`dev-login: HTTP ${res.status()}`)
    const page = await ctx.newPage()
    await page.goto('/#start')
    await page.getByRole('heading', { name: /Set up VisualCI/ }).waitFor({ timeout: 10000 })
    // The survey waits until the GitHub App is installed (then shows below the projects until the first one): a new
    // account's first step is the App.
    if ((await page.getByRole('heading', { name: 'How did you hear about VisualCI?' }).count()) > 0)
      throw new Error('a new account sees the "How did you hear" survey before installing the GitHub App')
    const url = new URL(page.url())
    if (url.pathname === '/' || url.hash) throw new Error(`a new account stayed on ${page.url()}`)
    console.log(`new account: lands on ${url.pathname} with the checklist and no survey yet`)

    // Sign out from there.
    await page.locator('summary[aria-label="Account"]').click()
    await page.getByRole('button', { name: 'Sign out' }).click()
    // Signed out, `/` is the landing page with its sign-in.
    await page.waitForURL((u) => u.pathname === '/', { timeout: 5000 })
    await page.getByText(/sign in/i).first().waitFor({ timeout: 5000 })
    if ((await page.locator('summary[aria-label="Account"]').count()) > 0) throw new Error('the account menu is still there')
    console.log('sign out: the sign-in page shows')
    await ctx.close()
  }
  {
    const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1440, height: 900 } })
    const res = await ctx.request.post('/auth/dev-login', { data: { email: EMAIL } })
    if (!res.ok()) throw new Error(`dev-login: HTTP ${res.status()}`)
    const build = await (await ctx.request.get('/api/ui/orgs/acme/projects/web/builds/3')).json()
    const row = build.snapshots.find((s) => s.name === 'dashboard/1440-light')
    if (!row) throw new Error('no dashboard/1440-light in acme/web build 3')
    const page = await ctx.newPage()
    await page.goto(`/acme/web/builds/3/snapshots/${row.id}`, { waitUntil: 'networkidle' })
    await page.locator('.shot img').first().waitFor()
    const heights = await page.evaluate(() =>
      [...document.querySelectorAll('.shot img')].map((i) => Math.round(i.getBoundingClientRect().height)),
    )
    if (!heights.length || heights.some((h) => h <= 100)) throw new Error(`snapshot images render too small: ${heights.join(', ')} px tall`)
    console.log(`snapshot images: ${heights.join(', ')} px tall`)
    await ctx.close()
  }
  {
    // The homepage shows the top of this 1440-wide shot, cropped to 1440 × 1100 (landing-screenshots.css)
    const CROP = 1100
    const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 1440, height: 900 } })
    const res = await ctx.request.post('/auth/dev-login', { data: { email: EMAIL } })
    if (!res.ok()) throw new Error(`dev-login: HTTP ${res.status()}`)
    const build = await (await ctx.request.get('/api/ui/orgs/acme/projects/web/builds/3')).json()
    const row = build.snapshots.find((s) => s.name === 'receipt.pdf')
    if (!row) throw new Error('no receipt.pdf in acme/web build 3')
    const page = await ctx.newPage()
    await page.goto(`/acme/web/builds/3/snapshots/${row.id}`, { waitUntil: 'networkidle' })
    await page.locator('.region').first().waitFor()
    const top = await page.evaluate(() =>
      Math.min(...[...document.querySelectorAll('.region')].map((r) => r.getBoundingClientRect().top + window.scrollY)),
    )
    if (top + 20 > CROP) throw new Error(`the homepage's PDF shot: the first region box starts at ${Math.round(top)} px, below its ${CROP} px crop`)
    console.log(`homepage PDF shot: a region box at ${Math.round(top)} px, inside the ${CROP} px crop`)
    await ctx.close()
  }
  {
    // One context per sign-in, made once: tabs asking for the same one at once share its promise
    const contexts = {}
    const context = (signedIn) =>
      (contexts[signedIn] ??= (async () => {
        const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 390, height: 844 } })
        // The public gallery's images (/screenshots/ lists production's ~1,000) come from app.visualci.com: answered
        // here, as lightbox.mjs answers them, so waiting for a quiet network never waits on production (the wait for
        // /screenshots/ ran out at 30 s in CI's run 49355146821). The check measures widths, which the images' width
        // and height attributes set, not their pixels.
        await ctx.route(`${GALLERY}/**`, (route) => route.fulfill({ status: 200, contentType: 'image/png', body: PNG }))
        if (signedIn) {
          const res = await ctx.request.post('/auth/dev-login', { data: { email: signInEmail(signedIn) } })
          if (!res.ok()) throw new Error(`dev-login: HTTP ${res.status()}`)
        }
        return ctx
      })())
    const wide = []
    let checked = 0
    // A text file isn't a page: the browser would download it
    const queue = pages().filter(([, , , , shot = {}]) => !shot.text)
    const check = async ([name, target, signedIn]) => {
      const ctx = await context(signedIn)
      const api = async (path) => {
        const res = await ctx.request.get(path)
        if (!res.ok()) throw new Error(`${path}: HTTP ${res.status()}`)
        return res.json()
      }
      const path = typeof target === 'function' ? await target(api) : target
      const page = await ctx.newPage()
      await page.goto(path, { waitUntil: 'networkidle' })
      await page.evaluate(() => document.fonts.ready)
      await page.waitForLoadState('networkidle')
      // The page can't scroll sideways (html and body clip), so measure what's laid out past the right edge instead:
      // anything there is cut off. A box that scrolls on its own (a code block) may be wider; what's inside it is fine.
      const { width, innerWidth, culprits } = await page.evaluate(() => {
        const vw = window.innerWidth
        // An absolutely placed element is inside a scroll box only when its containing block is too: an .sr-only label
        // placed against body escapes the box and widens a phone's page (the members table, 8 Dec 2026).
        const scrolls = (el) => {
          const placed = ['absolute', 'fixed'].includes(getComputedStyle(el).position)
          for (let a = el.parentElement; a && a !== document.body; a = a.parentElement) {
            const o = getComputedStyle(a).overflowX
            if (o !== 'auto' && o !== 'scroll' && o !== 'hidden' && o !== 'clip') continue
            if (!placed || (el.offsetParent && (a === el.offsetParent || a.contains(el.offsetParent)))) return true
          }
          return false
        }
        const right = (el) => el.getBoundingClientRect().right
        const over = [...document.querySelectorAll('body *')].filter(
          (e) => right(e) > vw + 1 && !scrolls(e) && ![...e.children].some((c) => right(c) > vw + 1 && !scrolls(c)),
        )
        const name = (e) => `${e.tagName.toLowerCase()}${e.classList.length ? '.' + [...e.classList].join('.') : ''}`
        return {
          width: Math.max(vw, ...over.map((e) => Math.ceil(right(e)))),
          innerWidth: vw,
          culprits: [...new Set(over.slice(0, 4).map((e) => `${name(e)} (to ${Math.ceil(right(e))}px)`))],
        }
      })
      if (width > innerWidth) wide.push(`${name} (${path}): ${width}px wide in ${innerWidth}px: ${culprits.join(', ')}`)
      checked++
      await page.close()
    }
    // CAPTURE_WORKERS pages at once, as capture.mjs takes them: one at a time took about 1.5 minutes of CI's critical
    // path (sc-11988)
    const workers = Number(process.env.CAPTURE_WORKERS || 3)
    await Promise.all(
      Array.from({ length: workers }, async () => {
        for (let next = queue.shift(); next; next = queue.shift()) await check(next)
      }),
    )
    for (const ctx of await Promise.all(Object.values(contexts))) await ctx.close()
    wide.sort()
    if (wide.length) throw new Error(`pages wider than a 390px phone (cut off at the edge):\n  ${wide.join('\n  ')}`)
    console.log(`phone width: none of ${checked} pages is wider than 390px`)
  }
  {
    // An open Select holds the page still: the sticky header stays at the top and nothing moves, with the page
    // scrolled. Radix locks scrolling with overflow: hidden on body, which html's overflow-x: clip once kept from the
    // viewport, so body scrolled on its own and the header left the screen (8 Dec 2026). The open trigger keeps its
    // pointer, though Radix turns pointer events off on body.
    for (const [width, phone] of [
      [1440, false],
      [390, true],
    ]) {
      const ctx = await browser.newContext({ baseURL: BASE, viewport: { width, height: 700 }, isMobile: phone, hasTouch: phone })
      const res = await ctx.request.post('/auth/dev-login', { data: { email: EMAIL } })
      if (!res.ok()) throw new Error(`dev-login: HTTP ${res.status()}`)
      const page = await ctx.newPage()
      // Settled first, as for the width check: a late font or image moving the page isn't the Select's doing.
      await page.goto('/acme/web?tab=settings', { waitUntil: 'networkidle' })
      await page.evaluate(() => document.fonts.ready)
      const trigger = await page.getByRole('combobox', { name: 'PDF renderer' }).elementHandle({ timeout: 10000 })
      await trigger.evaluate((el) => window.scrollBy(0, el.getBoundingClientRect().top - innerHeight / 2))
      await page.waitForTimeout(200)
      const where = () =>
        page.evaluate((el) => {
          const t = el.getBoundingClientRect()
          return { scrollY, header: document.querySelector('.topbar').getBoundingClientRect().top, x: t.x, y: t.y }
        }, trigger)
      const before = await where()
      if (before.scrollY < 100) throw new Error(`select at ${width}px: the page didn't scroll (${before.scrollY}px)`)
      if (phone) await trigger.tap()
      else await trigger.click()
      await page.getByRole('listbox').waitFor({ timeout: 5000 })
      await page.waitForTimeout(200)
      const after = await where()
      if (after.header !== 0) throw new Error(`select at ${width}px: opening it moved the header to ${after.header}px`)
      if (Math.abs(after.x - before.x) > 0.5 || Math.abs(after.y - before.y) > 0.5)
        throw new Error(`select at ${width}px: opening it moved the page (${before.x},${before.y} to ${after.x},${after.y})`)
      if (!phone) {
        const cursor = await page.evaluate(([x, y]) => getComputedStyle(document.elementFromPoint(x, y)).cursor, [after.x + 20, after.y + 10])
        if (cursor !== 'pointer') throw new Error(`select at ${width}px: the open trigger's cursor is ${cursor}`)
      }
      console.log(`select at ${width}px: open with the page scrolled, the header and the page stay put`)
      await ctx.close()
    }
  }
} finally {
  await browser.close()
}
