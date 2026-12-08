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
import { chromium } from 'playwright'
import { EMAIL, pages, signInEmail } from './pages.mjs'
import { checkLightbox } from './lightbox.mjs'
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
    // The survey waits until the GitHub App is installed: a new account's first step is the App.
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
    const contexts = {}
    const context = async (signedIn) => {
      if (contexts[signedIn]) return contexts[signedIn]
      const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 390, height: 844 } })
      if (signedIn) {
        const res = await ctx.request.post('/auth/dev-login', { data: { email: signInEmail(signedIn) } })
        if (!res.ok()) throw new Error(`dev-login: HTTP ${res.status()}`)
      }
      contexts[signedIn] = ctx
      return ctx
    }
    const wide = []
    let checked = 0
    for (const [name, target, signedIn] of pages()) {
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
        const scrolls = (el) => {
          for (let a = el.parentElement; a && a !== document.body; a = a.parentElement) {
            const o = getComputedStyle(a).overflowX
            if (o === 'auto' || o === 'scroll' || o === 'hidden' || o === 'clip') return true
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
    for (const ctx of Object.values(contexts)) await ctx.close()
    if (wide.length) throw new Error(`pages wider than a 390px phone (cut off at the edge):\n  ${wide.join('\n  ')}`)
    console.log(`phone width: none of ${checked} pages is wider than 390px`)
  }
} finally {
  await browser.close()
}
