// The journeys (scripts/journeys/run.sh): a person going through VisualCI as production serves it, on the .test
// hosts, each step screenshotted. Each journey is a bug that reached production on 3 Dec 2026, written to fail
// on it.
//   node journeys.mjs --out <dir>
import { mkdir } from 'node:fs/promises'
import { chromium } from 'playwright'

const arg = (name, fallback) => {
  const i = process.argv.indexOf(`--${name}`)
  return i === -1 ? fallback : process.argv[i + 1]
}
const out = arg('out', 'out/journeys')
// `--only waitlist` runs the waitlist journey alone, against the app restarted with VISUALCI_WAITLIST=true (run.sh)
const only = arg('only', null)
const GITHUB = 'http://github.test:5198'
const SITE = 'https://visualci.test'
const APP = 'https://app.visualci.test'
const MCP = 'https://mcp.visualci.test'
const NO_MOTION = '*, *::before, *::after { animation: none !important; transition: none !important; caret-color: transparent !important; }'

await mkdir(out, { recursive: true })
const browser = await chromium.launch()
const failures = []

/** One journey in a fresh browser (no cookies), its steps' screenshots named `<journey>/<nn>-<step>`. */
async function journey(name, steps) {
  if ((only ?? 'all') !== (name === 'waitlist-keeps-new-people-out' ? 'waitlist' : 'all')) return
  const context = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1280, height: 800 } })
  // Nothing reaches production: the site's figures come from VisualCI's own gallery on app.visualci.com, which
  // changes when its screenshots are approved (and loaded in some runs, not others). Refused, each shows its
  // description, the same every run.
  await context.route(/^https:\/\/([a-z0-9-]+\.)*visualci\.com\//, (route) => route.fulfill({ status: 404, body: '' }))
  const page = await context.newPage()
  let n = 0
  const shot = async (step) => {
    await page.waitForLoadState('networkidle').catch(() => {})
    await page.addStyleTag({ content: NO_MOTION }).catch(() => {})
    await page.evaluate(() => document.fonts.ready).catch(() => {})
    n++
    await mkdir(`${out}/${name}`, { recursive: true })
    await page.screenshot({ path: `${out}/${name}/${String(n).padStart(2, '0')}-${step}.png`, fullPage: true })
  }
  try {
    await steps({ page, context, shot })
    console.log(`ok   ${name}`)
  } catch (error) {
    failures.push(name)
    console.log(`FAIL ${name}: ${error.message.split('\n')[0]}`)
    console.log(`     at ${page.url()}`)
    await shot('failed').catch(() => {})
  } finally {
    await context.close()
  }
}

function expect(condition, message) {
  if (!condition) throw new Error(message)
}

const host = (page) => new URL(page.url()).host
const path = (page) => new URL(page.url()).pathname

/** Signs in from the site's landing page, through the GitHub stub, and returns on the app. */
async function signInFromSite(page, shot) {
  await page.goto(`${SITE}/`)
  await shot('site')
  await page.getByRole('link', { name: 'Sign in with GitHub' }).first().click()
  await page.waitForURL((url) => url.host === 'app.visualci.test', { timeout: 15000 })
  await page.waitForLoadState('networkidle')
}

// 1. Signed out on the site: Sign in, "GitHub", then the app's dashboard, never the site again, never an API path
//    (the cookie-name bounce; sign-in landing on /api/ui/me).
await journey('sign-in-from-the-site', async ({ page, shot }) => {
  await signInFromSite(page, shot)
  expect(!path(page).startsWith('/api/'), `signing in landed on ${path(page)}`)
  await page.locator('h1, h2').first().waitFor()
  expect(host(page) === 'app.visualci.test', `signing in ended on ${host(page)}`)
  await shot('dashboard')
  const me = await page.evaluate(() => fetch('/api/ui/me', { headers: { accept: 'application/json' } }).then((r) => r.status))
  expect(me === 200, `signed in, /api/ui/me answers ${me}`)
})

// 2. Signed in, the site's "Open app" stays in the app (the cookie-name bounce: the app's / sent everyone back to
//    the site).
await journey('open-app-stays-in-the-app', async ({ page, shot }) => {
  await signInFromSite(page, shot)
  await page.goto(`${SITE}/`)
  const open = page.getByRole('link', { name: /Open app/ }).first()
  await open.waitFor({ timeout: 10000 })
  await shot('site-signed-in')
  await open.click()
  await page.waitForLoadState('networkidle')
  await page.waitForTimeout(500)
  expect(host(page) === 'app.visualci.test', `"Open app" ended on ${page.url()}`)
  await shot('app')
})

// 3. Signing out lands on the site, and the app's / then sends the visitor to the site: the landing page never shows
//    on the app's host (sign-out showed the landing page at app.visualci.com).
await journey('sign-out-lands-on-the-site', async ({ page, shot }) => {
  await signInFromSite(page, shot)
  await page.goto(`${APP}/?all=1`)
  await page.getByRole('button', { name: 'Account' }).or(page.locator('summary[aria-label="Account"]')).first().click()
  await shot('account-menu')
  await page.getByRole('button', { name: 'Sign out' }).or(page.getByText('Sign out', { exact: true })).first().click()
  await page.waitForURL((url) => url.host === 'visualci.test', { timeout: 15000 })
  await shot('site-after-sign-out')
  await page.goto(`${APP}/`)
  await page.waitForLoadState('networkidle')
  expect(host(page) === 'visualci.test', `signed out, the app's / stayed on ${page.url()}`)
})

// 4. Signed out, an app page asks to sign in and comes back to it; the page's own API call is never where sign-in
//    returns (sign-in landing on /api/ui/me).
await journey('sign-in-returns-to-the-page', async ({ page, shot }) => {
  await page.goto(`${APP}/account`)
  await shot('signed-out-page')
  // What the page's client did before it asked for JSON: a signed-out API call a browser could follow
  await page.evaluate(() => fetch('/api/ui/me', { headers: { accept: 'text/html' }, redirect: 'manual' }))
  await page.getByRole('link', { name: 'Sign in with GitHub' }).first().click()
  await page.waitForURL((url) => url.host === 'app.visualci.test' && !url.pathname.startsWith('/auth/'), { timeout: 15000 })
  await page.waitForLoadState('networkidle')
  expect(path(page) === '/account', `sign-in returned to ${page.url()}, not /account`)
  await shot('back-on-the-page')
  // And from the site, after that API call: the dashboard, not the JSON
  await page.evaluate(() => fetch('/auth/logout', { method: 'POST', headers: { accept: 'application/json' } }))
  await page.goto(`${APP}/account`)
  await page.evaluate(() => fetch('/api/ui/me', { headers: { accept: 'text/html' }, redirect: 'manual' }))
  await signInFromSite(page, shot)
  expect(!path(page).startsWith('/api/'), `signing in from the site landed on ${path(page)}`)
})

// 5. MCP clients: initialize on the MCP host is answered (an OAuth challenge or a session), never refused by the host
//    check (MCP's Host 403), and no other host serves /mcp.
await journey('mcp-on-its-own-host', async ({ page }) => {
  const initialize = {
    jsonrpc: '2.0',
    id: 1,
    method: 'initialize',
    params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'journeys', version: '1' } },
  }
  const post = (url) =>
    page.request.post(url, {
      data: initialize,
      headers: { accept: 'application/json, text/event-stream', 'content-type': 'application/json' },
      failOnStatusCode: false,
    })
  const mcp = await post(`${MCP}/mcp`)
  expect([200, 401].includes(mcp.status()), `initialize on the MCP host answered ${mcp.status()}: ${(await mcp.text()).slice(0, 200)}`)
  if (mcp.status() === 401) {
    const challenge = mcp.headers()['www-authenticate'] ?? ''
    expect(challenge.includes('resource_metadata'), `the MCP host's 401 has no OAuth challenge: ${challenge}`)
  }
  const app = await post(`${APP}/mcp`)
  expect(app.status() === 404, `the app's host answered /mcp with ${app.status()}`)
})

// 6. With sign-ups closed (VISUALCI_WAITLIST=true, as production runs until launch), someone new signing in from the
//    site lands on the waitlist page, never in the app.
await journey('waitlist-keeps-new-people-out', async ({ page, shot }) => {
  const set = await page.request.post(`${GITHUB}/_stub/person`, {
    data: { id: 777001, login: 'journey-newcomer', name: 'New Comer', email: 'newcomer@journeys.test' },
  })
  expect(set.ok(), `the stub refused a new person: ${set.status()}`)
  await page.goto(`${SITE}/`)
  await page.getByRole('link', { name: 'Sign in with GitHub' }).first().click()
  await page.waitForURL((url) => url.host === 'app.visualci.test', { timeout: 15000 })
  await page.waitForLoadState('networkidle')
  await shot('after-sign-in')
  const text = await page.locator('body').innerText()
  expect(/VisualCI opens/.test(text) && text.includes('newcomer@journeys.test'), `someone new wasn't put on the waitlist: ${page.url()}`)
  const me = await page.evaluate(() => fetch('/api/ui/me', { headers: { accept: 'application/json' } }).then((r) => r.status))
  expect(me === 401, `someone on the waitlist is signed in (/api/ui/me answers ${me})`)
})

await browser.close()
if (failures.length) {
  console.log(`${failures.length} journeys failed: ${failures.join(', ')}`)
  process.exit(1)
}
