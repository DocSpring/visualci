// Behaviour checks in a real browser, against the seeded server capture.mjs uses. Exits 1 on the first failure.
//
//   node checks.mjs [--base-url http://127.0.0.1:5151]
//
// - A brand-new account opening `/` lands on its organization, with "How did you hear" and the setup checklist.
// - Sign out goes straight to the signed-out home page, with no refresh (it used to leave the page on screen).
// - No captured page scrolls sideways on a 390 px phone: a long line (a code block, a URL) has to scroll or wrap inside
//   its own box, not widen the page.
import { chromium } from 'playwright'
import { EMAIL, pages } from './pages.mjs'

const arg = (name, fallback) => {
  const i = process.argv.indexOf(name)
  return i > 0 ? process.argv[i + 1] : fallback
}
const BASE = arg('--base-url', 'http://127.0.0.1:5151')

const browser = await chromium.launch()
try {
  {
    const ctx = await browser.newContext({ baseURL: BASE })
    const email = `newcomer-${Date.now()}@example.com`
    const res = await ctx.request.post('/auth/dev-login', { data: { email } })
    if (!res.ok()) throw new Error(`dev-login: HTTP ${res.status()}`)
    const page = await ctx.newPage()
    await page.goto('/#start')
    await page.getByRole('heading', { name: 'How did you hear about VisualCI?' }).waitFor({ timeout: 10000 })
    await page.getByRole('heading', { name: /Set up VisualCI/ }).waitFor()
    const url = new URL(page.url())
    if (url.pathname === '/' || url.hash) throw new Error(`a new account stayed on ${page.url()}`)
    console.log(`new account: lands on ${url.pathname} with the card and the checklist`)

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
    const contexts = {}
    const context = async (signedIn) => {
      if (contexts[signedIn]) return contexts[signedIn]
      const ctx = await browser.newContext({ baseURL: BASE, viewport: { width: 390, height: 844 } })
      if (signedIn) {
        const res = await ctx.request.post('/auth/dev-login', { data: { email: EMAIL } })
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
      const { scrollWidth, innerWidth, culprit } = await page.evaluate(() => {
        const vw = window.innerWidth
        const over = [...document.querySelectorAll('body *')].filter((e) => {
          const right = (el) => el.getBoundingClientRect().right
          return right(e) > vw + 1 && ![...e.children].some((c) => right(c) > vw + 1)
        })
        const e = over[0]
        return {
          scrollWidth: document.documentElement.scrollWidth,
          innerWidth: vw,
          culprit: e ? `${e.tagName.toLowerCase()}.${[...e.classList].join('.')}` : null,
        }
      })
      if (scrollWidth > innerWidth) wide.push(`${name} (${path}): ${scrollWidth}px wide in ${innerWidth}px, ${culprit}`)
      checked++
      await page.close()
    }
    for (const ctx of Object.values(contexts)) await ctx.close()
    if (wide.length) throw new Error(`pages that scroll sideways at 390px:\n  ${wide.join('\n  ')}`)
    console.log(`phone width: none of ${checked} pages scrolls sideways at 390px`)
  }
} finally {
  await browser.close()
}
