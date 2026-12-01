// Behaviour checks in a real browser, against the seeded server capture.mjs uses. Exits 1 on the first failure.
//
//   node checks.mjs [--base-url http://127.0.0.1:5151]
//
// - A brand-new account opening `/` lands on its organization, with "How did you hear" and the setup checklist.
// - Sign out goes straight to the signed-out home page, with no refresh (it used to leave the page on screen).
import { chromium } from 'playwright'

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
} finally {
  await browser.close()
}
