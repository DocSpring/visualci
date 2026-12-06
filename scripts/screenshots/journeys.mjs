// The journeys (scripts/journeys/run.sh): a person going through VisualCI as production serves it, on the .test
// hosts, each step screenshotted. Each journey is a bug that reached production on 3 Dec 2026, written to fail
// on it.
//   node journeys.mjs --out <dir>
import { createHash, randomBytes } from 'node:crypto'
import { mkdir } from 'node:fs/promises'
import { createServer } from 'node:http'
import { chromium, request } from 'playwright'
import { STEADY_RASTER } from './raster.mjs'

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
// `html:root` outranks a single-class rule: the app's reduced-motion `.spinner { animation: … !important }` kept
// spinners turning under `*` alone (4 Dec 2026, a spinner caught mid-turn on 03-picker-refreshing)
const NO_MOTION = 'html:root *, html:root *::before, html:root *::after { animation: none !important; transition: none !important; caret-color: transparent !important; }'

await mkdir(out, { recursive: true })
const browser = await chromium.launch({ args: STEADY_RASTER })
const failures = []

/** One journey in a fresh browser (no cookies), its steps' screenshots named `<journey>/<step>`. */
async function journey(name, steps) {
  if ((only ?? 'all') !== (name === 'waitlist-keeps-new-people-out' ? 'waitlist' : 'all')) return
  const context = await browser.newContext({ ignoreHTTPSErrors: true, viewport: { width: 1280, height: 800 }, reducedMotion: 'reduce' })
  // No motion from the first paint, not only from the shot: a transition started before the shot can be caught midway
  await context.addInitScript((css) => {
    const add = () => document.head.appendChild(Object.assign(document.createElement('style'), { textContent: css }))
    if (document.head) add()
    else document.addEventListener('DOMContentLoaded', add)
  }, NO_MOTION)
  // Nothing reaches production: the site's figures come from VisualCI's own gallery on app.visualci.com, which
  // changes when its screenshots are approved (and loaded in some runs, not others). Refused, each shows its
  // description, the same every run.
  await context.route(/^https:\/\/([a-z0-9-]+\.)*visualci\.com\//, (route) => route.fulfill({ status: 404, body: '' }))
  const page = await context.newPage()
  const taken = new Set()
  // `syncing`: the shot is of the GitHub listing still loading. Every other shot waits for it to finish first: it runs in
  // a queued job after each sign-in, and a shot that catches it loading depends on timing (4 Dec 2026, build 517).
  // `{ fullPage: false }` for a modal: a full-page shot puts the fixed overlay and sticky header halfway down.
  // A shot is named by its step alone, never by a running number, so adding a step renames no other shot (5 Dec 2026:
  // #275 added two shots and every later one in its journey changed name); a step's name is used once per journey.
  const shot = async (step, { syncing = false, fullPage = true } = {}) => {
    if (taken.has(step)) throw new Error(`${name} shoots "${step}" twice: give each step its own name`)
    taken.add(step)
    await page.waitForLoadState('networkidle').catch(() => {})
    if (!syncing) await page.locator('.github-sync[aria-live]').first().waitFor({ state: 'detached', timeout: 30000 })
    await page.addStyleTag({ content: NO_MOTION }).catch(() => {})
    await page.evaluate(() => document.fonts.ready).catch(() => {})
    // Two frames, so a re-render the last request caused (a refetch after a finished import) has painted
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))).catch(() => {})
    await mkdir(`${out}/${name}`, { recursive: true })
    await page.screenshot({ path: `${out}/${name}/${step}.png`, fullPage })
  }
  try {
    await steps({ page, context, shot })
    console.log(`ok   ${name}`)
  } catch (error) {
    failures.push(name)
    console.log(`FAIL ${name}: ${error.message.split('\n')[0]}`)
    console.log(`     at ${page.url()}`)
    if (!taken.has('failed')) await shot('failed').catch(() => {})
  } finally {
    await context.close()
  }
}

/** Waits until the page's height has held for five frames in a row (a list re-rendering after a refetch). */
async function steadyHeight(page) {
  await page.waitForFunction(
    () =>
      new Promise((resolve) => {
        let last = -1
        let same = 0
        const tick = () => {
          const h = document.documentElement.scrollHeight
          same = h === last ? same + 1 : 0
          last = h
          if (same >= 5) resolve(true)
          else requestAnimationFrame(tick)
        }
        requestAnimationFrame(tick)
      }),
    null,
    { timeout: 10000 },
  )
}

function expect(condition, message) {
  if (!condition) throw new Error(message)
}

const host = (page) => new URL(page.url()).host
const path = (page) => new URL(page.url()).pathname

/** Signs in from the site's landing page, through the GitHub stub, and returns on the app. `step` names the site's
 *  shot: a journey that signs in again names each later one. */
async function signInFromSite(page, shot, step = 'site') {
  await page.goto(`${SITE}/`)
  await shot(step)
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
  // The logo: on an organization's page back to the app's home, on the app's home on to the site
  const slug = await page.evaluate(() =>
    fetch('/api/ui/me', { headers: { accept: 'application/json' } }).then((r) => r.json()).then((m) => m.organizations[0].slug),
  )
  await page.goto(`${APP}/${slug}`)
  await page.locator('h1').first().waitFor()
  const inApp = await page.locator('header .logo').getAttribute('href')
  expect(inApp === '/', `the logo on /${slug} links to ${inApp}`)
  await page.goto(`${APP}/?all=1`)
  await page.locator('h1').first().waitFor()
  const onHome = await page.locator('header .logo').getAttribute('href')
  expect(onHome === `${SITE}/`, `the logo on the app's home links to ${onHome}`)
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

// 6. An MCP client connecting through OAuth, as Claude Code or Cursor does: discovery on the MCP host, dynamic
//    registration, the consent page on the app host (signing in through GitHub first), the code for tokens, then
//    /mcp with the access token. Its token is for /mcp alone, and its refresh token gets a new one that works.
//    (/mcp refused every `vca_` OAuth access token until PR #145.)
await journey('mcp-client-connects-with-oauth', async ({ page, shot }) => {
  // The client's own HTTP calls: no browser cookies, so /mcp sees the bearer token alone
  const api = await request.newContext({ ignoreHTTPSErrors: true })
  let listener
  try {
    const json = async (response, what) => {
      const text = await response.text()
      expect(response.ok(), `${what} answered ${response.status()}: ${text.slice(0, 300)}`)
      return JSON.parse(text)
    }

    // Discover: /mcp names its authorization server, which names its endpoints
    const challenge = await api.post(`${MCP}/mcp`, { data: {}, headers: { accept: 'application/json, text/event-stream' } })
    expect(challenge.status() === 401, `signed out, /mcp answered ${challenge.status()}`)
    const resource = await json(await api.get(`${MCP}/.well-known/oauth-protected-resource/mcp`), 'the resource metadata')
    expect(resource.resource === `${MCP}/mcp`, `the resource metadata names ${resource.resource}`)
    expect(resource.authorization_servers?.includes(MCP), `its authorization servers: ${resource.authorization_servers}`)
    const server = await json(await api.get(`${MCP}/.well-known/oauth-authorization-server`), 'the server metadata')
    expect(server.authorization_endpoint === `${APP}/oauth/authorize`, `consent at ${server.authorization_endpoint}`)
    expect(server.token_endpoint === `${MCP}/oauth/token`, `tokens at ${server.token_endpoint}`)
    expect(server.code_challenge_methods_supported?.includes('S256'), 'the server offers no S256 PKCE')

    // The client's loopback listener, as a desktop client runs one: it takes the code from the redirect. On a port the
    // OS picks, never a fixed one (6 Dec 2026, run 47649977268: "listen EADDRINUSE: address already in use
    // 127.0.0.1:33418").
    listener = createServer((req, res) => {
      res.writeHead(200, { 'content-type': 'text/html' })
      res.end('<p>Connected. You can close this tab.</p>')
    })
    await new Promise((resolve, reject) => listener.once('error', reject).listen(0, '127.0.0.1', resolve))
    // Register, with that loopback redirect as a desktop client does
    const redirect = `http://127.0.0.1:${listener.address().port}/callback`
    const client = await json(
      await api.post(server.registration_endpoint, {
        data: { client_name: 'Journeys MCP Client', redirect_uris: [redirect], token_endpoint_auth_method: 'none' },
      }),
      'registration',
    )
    expect(client.client_id, 'registration returned no client_id')

    // Authorize: PKCE (S256), signed out, so through GitHub first, then the consent page
    const verifier = randomBytes(32).toString('base64url')
    const challengeS256 = createHash('sha256').update(verifier).digest('base64url')
    const state = randomBytes(8).toString('hex')
    const authorize = new URL(server.authorization_endpoint)
    for (const [k, v] of Object.entries({
      response_type: 'code',
      client_id: client.client_id,
      redirect_uri: redirect,
      code_challenge: challengeS256,
      code_challenge_method: 'S256',
      scope: 'mcp',
      resource: `${MCP}/mcp`,
      state,
    }))
      authorize.searchParams.set(k, v)
    await page.goto(authorize.toString())
    expect(path(page) === '/login', `signed out, the consent page went to ${page.url()}, not the sign-in page`)
    await shot('sign-in')
    await page.getByRole('link', { name: 'Sign in with GitHub' }).click()
    await page.waitForURL((url) => url.host === 'app.visualci.test' && url.pathname === '/oauth/authorize', { timeout: 15000 })
    await page.getByRole('button', { name: 'Allow' }).waitFor()
    const consent = await page.locator('body').innerText()
    expect(consent.includes('Journeys MCP Client'), `the consent page doesn't name the client: ${consent.slice(0, 300)}`)
    expect(consent.includes('ada@journeys.test'), `the consent page doesn't say who's signed in: ${consent.slice(0, 300)}`)
    await shot('consent')
    await page.getByRole('button', { name: 'Allow' }).click()
    await page.waitForURL((url) => url.href.startsWith(redirect), { timeout: 15000 })
    const back = new URL(page.url())
    expect(back.searchParams.get('state') === state, `the redirect's state is ${back.searchParams.get('state')}`)
    const code = back.searchParams.get('code')
    expect(code, `no code in the redirect: ${page.url()}`)

    // Token: the code and the verifier for an access token (vca_) and a refresh token (vcr_)
    const tokens = await json(
      await api.post(server.token_endpoint, {
        form: {
          grant_type: 'authorization_code',
          code,
          code_verifier: verifier,
          client_id: client.client_id,
          redirect_uri: redirect,
          resource: `${MCP}/mcp`,
        },
      }),
      'the token exchange',
    )
    expect(tokens.access_token?.startsWith('vca_'), `the access token isn't a vca_ token: ${tokens.access_token?.slice(0, 4)}`)
    expect(tokens.refresh_token?.startsWith('vcr_'), `the refresh token isn't a vcr_ token: ${tokens.refresh_token?.slice(0, 4)}`)

    // Use: initialize, tools/list and whoami on /mcp with the access token
    const rpc = async (token, method, params = {}, at = '/mcp') =>
      api.post(`${MCP}${at}`, {
        data: { jsonrpc: '2.0', id: 1, method, params },
        headers: { authorization: `Bearer ${token}`, accept: 'application/json, text/event-stream' },
        failOnStatusCode: false,
      })
    const result = async (response, what) => {
      const body = await json(response, what)
      expect(!body.error, `${what}: ${JSON.stringify(body.error)}`)
      return body.result
    }
    const init = { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'journeys', version: '1' } }
    const initialized = await result(await rpc(tokens.access_token, 'initialize', init), 'initialize')
    expect(initialized.serverInfo, `initialize returned no serverInfo: ${JSON.stringify(initialized)}`)
    const listed = await result(await rpc(tokens.access_token, 'tools/list'), 'tools/list')
    const names = listed.tools.map((t) => t.name)
    for (const tool of ['whoami', 'list_builds', 'get_build'])
      expect(names.includes(tool), `tools/list has no ${tool}: ${names.join(', ')}`)
    const whoami = await result(
      await rpc(tokens.access_token, 'tools/call', { name: 'whoami', arguments: {} }),
      'whoami',
    )
    const me = whoami.structuredContent
    expect(me?.email === 'ada@journeys.test', `whoami is ${me?.email}, not the signed-in person`)
    expect(me?.via?.source === 'oauth', `whoami says it came through ${JSON.stringify(me?.via)}`)

    // The token is for /mcp alone: the admin endpoint refuses it (scope mcp, and Ada isn't staff)
    const admin = await rpc(tokens.access_token, 'tools/list', {}, '/mcp/admin')
    expect([401, 403].includes(admin.status()), `/mcp/admin answered the mcp token with ${admin.status()}`)

    // Refresh: a new access token, which works on /mcp
    const refreshed = await json(
      await api.post(server.token_endpoint, {
        form: {
          grant_type: 'refresh_token',
          refresh_token: tokens.refresh_token,
          client_id: client.client_id,
          resource: `${MCP}/mcp`,
        },
      }),
      'the refresh',
    )
    expect(refreshed.access_token?.startsWith('vca_'), 'the refresh gave no vca_ token')
    expect(refreshed.access_token !== tokens.access_token, 'the refresh gave the same access token')
    const again = await result(await rpc(refreshed.access_token, 'tools/list'), 'tools/list with the refreshed token')
    expect(again.tools.some((t) => t.name === 'whoami'), 'the refreshed token lists no whoami')
  } finally {
    await api.dispose()
    listener?.close()
  }
})

// The GitHub App's set-up (sc-9027), from the bugs of 3 Dec 2026: setting up an organization with hundreds of
// repositories ran past the 30 s request limit while it made a project for each one.

/** The stub's controls. */
async function stub(page, path, data) {
  const r = await page.request.post(`${GITHUB}${path}`, { data: data ?? {} })
  expect(r.ok(), `the GitHub stub refused ${path}: ${r.status()}`)
  return r.json()
}

/** Signs `who` in from the site (someone new gets their own organization). */
async function signInAs(page, shot, who, step = 'site') {
  await stub(page, '/_stub/person', who)
  await signInFromSite(page, shot, step)
}

/** "Install on GitHub" from the app: the stub installs the App and sends the browser back to the Setup URL, which
 *  sets it up and lands on the repository picker. Returns the picker's organization and installation. */
async function install(page) {
  const started = Date.now()
  await page.goto(`${APP}/github/install`)
  await page.waitForURL((url) => url.host === 'app.visualci.test' && /^\/[^/]+\/repositories$/.test(url.pathname), { timeout: 20000 })
  await page.getByRole('heading', { name: 'Add repositories' }).waitFor()
  const url = new URL(page.url())
  const installation = url.searchParams.get('installation') ?? ''
  expect(/^\d+$/.test(installation), `the picker's address names installation ${JSON.stringify(installation)}`)
  return { org: url.pathname.split('/')[1], installation, seconds: (Date.now() - started) / 1000 }
}

const api = (page, path) => page.evaluate((p) => fetch(p, { headers: { accept: 'application/json' } }).then((r) => r.json()), path)
const bigOwner = { id: 600001, login: 'journey-owner', name: 'Owen Journey', email: 'owner@journeys.test' }

// 8. An organization with 300 repositories, installed on all of them: set up in seconds with no projects, on the
//    picker, which pages and searches; picking two makes exactly two, with their progress, then the next step.
await journey('setup-picks-from-300-repositories', async ({ page, shot }) => {
  await signInAs(page, shot, bigOwner)
  await stub(page, '/_stub/target', { account: { id: 880001, login: 'journey-big', type: 'Organization' }, selection: 'all', count: 300 })
  const { org, seconds } = await install(page)
  expect(org === 'journey-big', `set up for ${org}`)
  expect(seconds < 10, `setting it up took ${seconds} s`)
  const before = await api(page, `/api/ui/orgs/${org}`)
  expect(before.projects.length === 0, `setting it up made ${before.projects.length} projects`)
  await page.getByText('1–50 of 300').waitFor()
  await shot('picker')
  await page.getByRole('button', { name: 'Next page' }).click()
  await page.getByText('51–100 of 300').waitFor()
  // Pick all on the page: the count holds through a search, and the box clears the page again
  const pageBox = page.getByRole('checkbox', { name: 'Pick every repository on this page' })
  await pageBox.check()
  await page.getByText('50 picked').waitFor()
  await shot('page-2')
  await page.getByRole('searchbox', { name: 'Search repositories' }).fill('repo-29')
  await page.getByText('1–10 of 10').waitFor()
  expect(await page.getByText('50 picked').isVisible(), 'the picked count after searching')
  await shot('search')
  await page.getByRole('searchbox', { name: 'Search repositories' }).fill('')
  await page.getByText('1–50 of 300').waitFor()
  await page.getByRole('button', { name: 'Next page' }).click()
  await page.getByText('51–100 of 300').waitFor()
  await pageBox.uncheck()
  await page.getByText('Nothing picked yet').waitFor()
  expect(await page.getByRole('button', { name: 'Add repositories' }).isDisabled(), 'the add button with nothing picked')
  await page.getByRole('button', { name: 'Previous page' }).click()
  await page.getByText('1–50 of 300').waitFor()
  for (const name of ['journey-big/repo-001', 'journey-big/repo-002']) {
    await page.getByRole('checkbox', { name }).check()
  }
  await page.getByText('2 picked').waitFor()
  await shot('picked')
  // From the click until the importer replaces the picker, the pick stays exactly as it was (it flashed "Nothing
  // picked yet" with its boxes cleared while the importer loaded)
  await page.evaluate(() => {
    const seen = (window.__pickChanges = [])
    const check = () => {
      const bar = document.querySelector('.picker-bar')
      if (!bar) return
      const text = bar.textContent ?? ''
      if (!text.includes('2 picked')) seen.push(`bar: ${text}`)
      for (const row of document.querySelectorAll('.picker-row label')) {
        const name = row.querySelector('.picker-name')?.textContent ?? ''
        const box = row.querySelector('input[type=checkbox]')
        if (['journey-big/repo-001', 'journey-big/repo-002'].includes(name) && box && !box.checked) seen.push(`${name} unchecked`)
      }
    }
    new MutationObserver(check).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true })
  })
  await page.getByRole('button', { name: 'Add 2 repositories' }).click()
  await page.getByRole('heading', { name: 'Added 2 projects' }).waitFor({ timeout: 30000 })
  const changes = await page.evaluate(() => window.__pickChanges)
  expect(changes.length === 0, `the pick changed before the importer showed: ${[...new Set(changes)].join('; ')}`)
  // The finished state, settled: the bar full, the next step offered, and the refetches that follow it done
  await page.getByRole('button', { name: 'Next: connect your coding agent' }).waitFor()
  await page.waitForFunction(() => {
    const bar = document.querySelector('.picker-progress progress')
    return bar instanceof HTMLProgressElement && bar.value === bar.max
  })
  await shot('added')
  const after = await api(page, `/api/ui/orgs/${org}`)
  expect(after.projects.length === 2, `picking two made ${after.projects.length} projects`)
  // Next comes the coding agent, which then adds VisualCI to CI from a prompt filled in for the project
  await page.getByRole('button', { name: 'Next: connect your coding agent' }).click()
  await page.waitForURL((url) => url.pathname === `/${org}`)
  await page.getByRole('radiogroup', { name: 'Coding agent' }).waitFor()
  await shot('next-step')
  await page.getByRole('button', { name: 'Add VisualCI to CI' }).click()
  const prompt = page.locator('figure.code', { hasText: 'Paste this into your coding agent' })
  const text = await prompt.locator('pre').innerText()
  const project = `${org}/${after.projects[0].slug}`
  expect(text.includes(`Set up VisualCI for the project ${project}`) && text.includes('create_project_token'), `the prompt: ${text}`)
  await shot('add-to-ci')
  await page.getByRole('button', { name: 'I’ll set it up myself' }).click()
  await page.getByRole('button', { name: 'Create a token' }).waitFor()
  await shot('add-to-ci-myself')
})

// 9. Uninstalled and installed again (Nathan's case on 3 Dec 2026, a new installation ID): the same organization, its
//    projects moved to the new installation, no new organization and no new projects.
await journey('reinstall-keeps-the-organization-and-projects', async ({ page, shot }) => {
  await signInAs(page, shot, bigOwner)
  const old = (await (await page.request.get(`${GITHUB}/_stub/installations`)).json()).find((i) => i.account.login === 'journey-big' && !i.deleted)
  expect(old, 'no installation on journey-big to remove')
  await stub(page, '/_stub/uninstall', { id: old.id })
  await stub(page, '/_stub/target', { reuse: old.id })
  const { org, installation } = await install(page)
  expect(org === 'journey-big', `installed again, it was set up for ${org}`)
  expect(installation !== String(old.id), 'the same installation ID')
  const slugs = (await api(page, '/api/ui/me')).organizations.map((o) => o.slug)
  expect(!slugs.some((s) => s.startsWith('journey-big-')), `a second organization: ${slugs.join(', ')}`)
  const projects = (await api(page, `/api/ui/orgs/${org}`)).projects
  expect(projects.length === 2, `${projects.length} projects after installing again`)
  await page.getByText('Already a project').first().waitFor()
  await shot('picker-after-reinstall')
})

// 10. One person, two installations: their own account sets up their own organization, an organization's makes one
//     named after it, and each has its own picker. Someone else can't claim the person's installation.
await journey('personal-and-organization-installations', async ({ page, shot }) => {
  await signInAs(page, shot, { id: 600002, login: 'journey-solo', name: 'Sol Journey', email: 'solo@journeys.test' })
  const personal = await install(page)
  const me = await api(page, '/api/ui/me')
  expect(personal.org !== 'journey-team', `own account set up for ${personal.org}`)
  await page.getByText('1–3 of 3').waitFor()
  await shot('own-account-picker')
  await stub(page, '/_stub/target', { account: { id: 880002, login: 'journey-team', type: 'Organization' }, selection: 'selected', count: 5 })
  const team = await install(page)
  expect(team.org === 'journey-team', `the organization's installation set up for ${team.org}`)
  await page.getByText('1–5 of 5').waitFor()
  await shot('organization-picker')
  await page.goto(`${APP}/${personal.org}/repositories`)
  await page.getByText('1–3 of 3').waitFor()
  expect((await page.locator('body').innerText()).includes('journey-solo/repo-001'), `own picker: ${me.email}`)

  // Someone else, signed in, can't set up journey-solo's installation
  await stub(page, '/_stub/person', { id: 600003, login: 'journey-other', name: 'Otto Journey', email: 'other@journeys.test' })
  await page.evaluate(() => fetch('/auth/logout', { method: 'POST', headers: { accept: 'application/json' } }))
  await page.context().clearCookies()
  await signInFromSite(page, shot, 'site-someone-else')
  await page.goto(`${APP}/github/setup?installation_id=${personal.installation}&refreshed=1`)
  await page.getByText("That installation isn't yours").waitFor()
  await shot('not-yours')
})

// 10b. Signing in redirects at once (4 Dec 2026: the callback listed every repository first, 6.3 s for Nathan): at most
//      three GitHub calls in the callback and about a second, even when GitHub is slow to list installations. The
//      listing follows in the background: the picker shows the last sign-in's repositories meanwhile, says when the
//      listing failed, and "Try again" lists them.
await journey('sign-in-redirects-at-once-and-lists-after', async ({ page, shot }) => {
  const quick = { id: 600004, login: 'journey-quick', name: 'Quinn Journey', email: 'quick@journeys.test' }
  await signInAs(page, shot, quick)
  await stub(page, '/_stub/target', { account: { id: 600004, login: 'journey-quick', type: 'User' }, selection: 'all', count: 120 })
  const { org } = await install(page)
  await page.getByText('1–50 of 120').waitFor()

  const signOut = async () => {
    await page.evaluate(() => fetch('/auth/logout', { method: 'POST', headers: { accept: 'application/json' } }))
    await page.context().clearCookies()
  }
  // Signed in again with GitHub slow to list installations: the callback doesn't wait for it
  await signOut()
  await stub(page, '/_stub/listing', { slow_ms: 8000 })
  await stub(page, '/_stub/requests/clear')
  let asked = 0
  let answered = 0
  const onRequest = (r) => r.url().includes('/auth/github/callback') && (asked = Date.now())
  const onResponse = (r) => r.url().includes('/auth/github/callback') && (answered = Date.now())
  page.on('request', onRequest)
  page.on('response', onResponse)
  await signInFromSite(page, shot, 'site-github-slow')
  page.off('request', onRequest)
  page.off('response', onResponse)
  expect(asked > 0 && answered >= asked, 'never saw the sign-in callback')
  const ms = answered - asked
  // The server's own time is in its log ("sign-in callback", elapsed_ms); in the browser, on a busy CI box, allow a
  // little more. The listing alone takes 8 s here, so a callback that waited for it fails either way
  expect(ms < 1500, `the sign-in callback took ${ms} ms`)
  const timed = await (await page.request.get(`${GITHUB}/_stub/timed`)).json()
  // The callback's calls are the stub's calls after the browser's own GET /login/oauth/authorize (which sends it to the
  // callback) that finished before the callback answered: counted by order, not from `asked`. Both clocks are whole
  // milliseconds and the browser's events reach this process late, so a window from `asked` both took in authorize
  // (5 Dec 2026, run 47531375940: "4 GitHub calls") and could leave out the callback's first call
  const from = timed.findLastIndex((c) => c.call === 'GET /login/oauth/authorize')
  expect(from >= 0, 'the stub never saw the sign-in authorize request')
  const inCallback = timed
    .slice(from + 1)
    .filter((c) => c.finished !== null && c.finished <= answered)
    .map((c) => c.call)
  expect(inCallback.length <= 3, `the sign-in callback made ${inCallback.length} GitHub calls: ${inCallback.join(', ')}`)

  // An installation set up meanwhile waits on the listing: the page that loads itself again every second, served once
  // without its refresh so the shot can't catch a reload (aborting the reload shows Chrome's error page instead)
  const setup = `${APP}/github/setup?installation_id=9999999&refreshed=1`
  await page.route(setup, async (route) => {
    const response = await route.fetch()
    const body = (await response.text()).replace(/<meta http-equiv="refresh"[^>]*>/, '')
    await route.fulfill({ response, body })
  })
  await page.goto(setup)
  await page.getByText('Finding your GitHub repositories…').waitFor()
  await shot('finding-repositories', { syncing: true })
  await page.unroute(setup)

  // The picker meanwhile: the last sign-in's repositories, while the new listing loads
  await page.goto(`${APP}/${org}/repositories`)
  await page.getByText('1–50 of 120').waitFor()
  await page.getByText('Loading your repositories from GitHub…').waitFor()
  await shot('picker-refreshing', { syncing: true })
  await page.getByText('Loading your repositories from GitHub…').waitFor({ state: 'detached', timeout: 25000 })

  // A listing GitHub fails: said so, the last one kept, and "Try again" lists them
  await stub(page, '/_stub/listing', { fail: true })
  await signOut()
  await signInFromSite(page, shot, 'site-listing-fails')
  await page.goto(setup)
  await page.getByText("Couldn't read your GitHub repositories").waitFor({ timeout: 15000 })
  await shot('setup-listing-failed')
  await page.goto(`${APP}/${org}/repositories`)
  await page.getByText('Couldn’t load your repositories from GitHub.').waitFor({ timeout: 15000 })
  expect(await page.getByText('1–50 of 120').isVisible(), 'a failed listing kept the last one')
  await shot('picker-listing-failed')
  await stub(page, '/_stub/listing', {})
  await page.getByRole('button', { name: 'Try again' }).click()
  await page.getByText('Couldn’t load your repositories from GitHub.').waitFor({ state: 'detached', timeout: 15000 })
  await page.getByText('1–50 of 120').waitFor()

  // Another host's unknown path: the 404 page
  const missing = await page.goto(`${APP.replace('app.', 'api.')}/nothing-here`)
  expect(missing.status() === 404, `an unknown API host path answered ${missing.status()}`)
  await shot('not-found')
})

// 11. The App is public: an installation on an account with no VisualCI user stays unclaimed, and its deliveries
//     answer 200 without errors (nothing queued to retry).
await journey('strangers-installation-stays-unclaimed', async ({ page }) => {
  const account = { id: 990001, login: 'journey-stranger', type: 'User' }
  const repo = { id: 990101, full_name: 'journey-stranger/site' }
  const deliveries = [
    ['installation', { action: 'created', installation: { id: 99001, account }, repositories: [repo], sender: { id: 990001 } }],
    ['push', { ref: 'refs/heads/old', deleted: true, repository: repo, installation: { id: 99001 } }],
    ['workflow_run', { action: 'completed', repository: repo, installation: { id: 99001 },
      workflow_run: { head_sha: 'abc', conclusion: 'failure', html_url: 'https://github.com/journey-stranger/site/actions/runs/1' } }],
    ['installation_repositories', { action: 'added', installation: { id: 99001, account }, repositories_added: [repo], sender: { id: 990001 } }],
  ]
  for (const [kind, event] of deliveries) {
    const r = await stub(page, '/_stub/webhook', { kind, event })
    expect(r.status === 200, `${kind}: HTTP ${r.status} ${r.body}`)
  }
  const status = await (await page.request.get(`${APP.replace('app.', 'api.')}/status`)).json()
  expect(status.forge_posts_failed === 0 && status.forge_posts_retrying === 0, `forge posts failing: ${JSON.stringify(status)}`)
})

// 12. The organization's settings: its admin renames it, hides the setup steps and shows them again (complete or
//     not, 4 Dec 2026: a finished checklist couldn't be brought back), invites someone, and can't leave their own
//     organization; the person invited sees the same page read-only, light and dark.
await journey('organization-settings', async ({ page, shot }) => {
  await signInAs(page, shot, { id: 600020, login: 'journey-admin', name: 'Ann Admin', email: 'admin@journeys.test' })
  const slug = (await api(page, '/api/ui/me')).organizations[0].slug
  await page.goto(`${APP}/${slug}`)
  await page.getByRole('heading', { name: /Set up VisualCI/ }).waitFor()
  await page.locator('.section-actions').getByRole('link', { name: 'Settings' }).click()
  await page.waitForURL((url) => url.pathname === `/${slug}/settings`)
  await page.getByRole('heading', { name: 'Settings', level: 1 }).waitFor()
  await shot('admin')

  await page.getByLabel('Display name').fill('Ann’s Team')
  await page.getByRole('button', { name: 'Save' }).first().click()
  await page.waitForFunction(async (s) => {
    const r = await fetch(`/api/ui/orgs/${s}`, { headers: { accept: 'application/json' } })
    return (await r.json()).name === 'Ann’s Team'
  }, slug)

  // Hidden here, gone from the organization's page; shown again, back
  const steps = page.getByRole('checkbox', { name: /Show getting started steps/ })
  expect(await steps.isChecked(), 'the setup steps start shown')
  await steps.uncheck()
  await page.waitForFunction(async (s) => {
    const r = await fetch(`/api/ui/orgs/${s}`, { headers: { accept: 'application/json' } })
    return (await r.json()).setup.shown === false
  }, slug)
  await page.goto(`${APP}/${slug}`)
  await page.getByRole('heading', { name: 'Projects', exact: true }).waitFor()
  expect((await page.getByRole('heading', { name: /Set up VisualCI/ }).count()) === 0, 'the hidden setup steps still show')
  await page.goto(`${APP}/${slug}/settings`)
  await steps.check()
  await page.goto(`${APP}/${slug}`)
  await page.getByRole('heading', { name: /Set up VisualCI/ }).waitFor()

  await page.goto(`${APP}/${slug}/settings`)
  await page.getByLabel('Email address or GitHub login').fill('journey-reader')
  await page.getByRole('button', { name: 'Invite' }).click()
  await page.getByText('Invited journey-reader').waitFor()
  expect(await page.getByRole('button', { name: 'Leave organization' }).isDisabled(), 'leaving your own organization is offered')
  await page.getByText('It’s your own organization.').waitFor()
  await shot('admin-invited')
  await page.emulateMedia({ colorScheme: 'dark' })
  await shot('admin-dark')
  await page.emulateMedia({ colorScheme: 'light' })

  // The person invited joins, and sees the settings read-only
  await stub(page, '/_stub/person', { id: 600021, login: 'journey-reader', name: 'Rhea Reader', email: 'reader@journeys.test' })
  await page.evaluate(() => fetch('/auth/logout', { method: 'POST', headers: { accept: 'application/json' } }))
  await page.context().clearCookies()
  await signInFromSite(page, shot, 'site-invited-member')
  await page.getByRole('button', { name: 'Accept' }).click()
  await page.waitForURL((url) => url.pathname === `/${slug}`)
  await page.goto(`${APP}/${slug}/settings`)
  await page.getByText('Only admins can change these.').waitFor()
  expect(await page.getByLabel('Display name').getAttribute('readonly') !== null, 'a read-only member can edit the name')
  expect(await page.getByRole('checkbox', { name: /Show getting started steps/ }).isDisabled(), 'a member can hide the setup steps')
  expect((await page.getByRole('button', { name: 'Save' }).count()) === 0, 'a member sees Save buttons')
  expect((await page.getByLabel('Email address or GitHub login').count()) === 0, 'a member can invite')
  expect(!(await page.getByRole('button', { name: 'Leave organization' }).isDisabled()), 'a member can’t leave')
  await shot('member')
  await page.emulateMedia({ colorScheme: 'dark' })
  await shot('member-dark')
})

// 13. An admin deletes a project from its Settings tab, typing its name: the organization's page says so, the
//     project's address is a 404, and the picker offers its repository again. The danger zone and the dialog, light
//     and dark.
await journey('delete-a-project', async ({ page, shot }) => {
  await signInAs(page, shot, bigOwner)
  const org = 'journey-big'
  const projects = (await api(page, `/api/ui/orgs/${org}`)).projects
  const victim = projects.find((p) => p.slug === 'repo-002')
  expect(victim, `no repo-002 project to delete: ${projects.map((p) => p.slug).join(', ')}`)
  await page.goto(`${APP}/${org}/${victim.slug}?tab=settings`)
  const zone = page.locator('.danger-zone')
  await zone.getByRole('heading', { name: 'Danger zone' }).waitFor()
  await zone.scrollIntoViewIfNeeded()
  await shot('danger-zone')
  await page.emulateMedia({ colorScheme: 'dark' })
  await shot('danger-zone-dark')
  await page.emulateMedia({ colorScheme: 'light' })
  await zone.getByRole('button', { name: 'Delete project' }).first().click()
  const dialog = page.getByRole('dialog', { name: `Delete ${victim.name}?` })
  await dialog.waitFor()
  const confirm = dialog.getByRole('button', { name: 'Delete project' })
  expect(await confirm.isDisabled(), 'the dialog deletes before the name is typed')
  await dialog.getByLabel(`Type ${victim.name} to confirm`).fill(victim.name)
  expect(!(await confirm.isDisabled()), 'the name is typed, but the dialog still refuses')
  await shot('dialog', { fullPage: false })
  await page.emulateMedia({ colorScheme: 'dark' })
  await shot('dialog-dark', { fullPage: false })
  await page.emulateMedia({ colorScheme: 'light' })
  await confirm.click()
  await page.waitForURL((url) => url.pathname === `/${org}`, { timeout: 15000 })
  await page.getByRole('status').getByText(`Deleted ${victim.name}`).waitFor()
  // The organization's page re-renders once its projects come back without the deleted one: wait for the table to list
  // them and the page's height to hold, or the full-page shot catches it mid-relayout at the viewport's height (4 Dec
  // 2026, build 619).
  const table = page.locator('table.tbl')
  await table.locator(`a[href="/${org}/${projects.find((p) => p.slug !== victim.slug).slug}"]`).first().waitFor()
  await table.locator(`a[href="/${org}/${victim.slug}"]`).first().waitFor({ state: 'detached' })
  await steadyHeight(page)
  await shot('deleted')
  const after = (await api(page, `/api/ui/orgs/${org}`)).projects
  expect(!after.some((p) => p.slug === victim.slug), `the organization still lists ${victim.slug}`)

  // Its address is gone
  const gone = await page.evaluate(
    (p) => fetch(p, { headers: { accept: 'application/json' } }).then((r) => r.status),
    `/api/ui/orgs/${org}/projects/${victim.slug}`,
  )
  expect(gone === 404, `the deleted project answers ${gone}`)
  await page.goto(`${APP}/${org}/${victim.slug}`)
  await page.waitForLoadState('networkidle')
  await shot('project-404')

  // Its repository can be picked again
  await page.goto(`${APP}/${org}/repositories`)
  await page.getByRole('searchbox', { name: 'Search repositories' }).fill('repo-002')
  await page.getByText('1–1 of 1').waitFor()
  const box = page.getByRole('checkbox', { name: `${org}/repo-002` })
  expect(await box.isEnabled(), 'the deleted project’s repository is still marked as a project')
  await shot('pickable-again')
})

// 7. With sign-ups closed (VISUALCI_WAITLIST=true, as production runs until launch), someone new signing in from the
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
